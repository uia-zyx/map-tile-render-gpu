"""Fixed offline Blender script. Invoke with render.py, not a web server."""
import argparse
import json
import math
import struct
from pathlib import Path
import sys
import time

import bpy
from mathutils import Vector, Matrix


def arguments():
    p = argparse.ArgumentParser()
    p.add_argument("--source", required=True)
    p.add_argument("--output", required=True)
    p.add_argument("--engine", choices=("cycles", "eevee"), required=True)
    p.add_argument("--device", choices=("cpu", "cuda", "optix", "hip", "oneapi", "metal", "auto"), required=True)
    p.add_argument("--size", type=int, required=True)
    p.add_argument("--samples", type=int, required=True)
    p.add_argument("--view", choices=("nadir", "oblique"), required=True)
    p.add_argument("--no-denoise", action="store_true")
    p.add_argument("--advanced-json", default="{}")
    p.add_argument("--xyz-span", type=float)
    p.add_argument("--xyz-tilt", type=int, default=0)
    p.add_argument("--xyz-azimuth", type=int, default=135)
    p.add_argument("--xyz-sun", nargs=3, type=float, default=(-0.48,-0.37,0.794))
    p.add_argument("--xyz-empty", action="store_true")
    p.add_argument("--xyz-sun-color", nargs=3, type=float, default=(1,1,1))
    p.add_argument("--xyz-ambient-color", nargs=3, type=float, default=(0.45,0.55,0.70))
    p.add_argument("--xyz-sun-angle", type=float, default=0.035)
    p.add_argument("--xyz-energy", type=float, default=3.0)
    p.add_argument("--xyz-ambient", type=float, default=0.5)
    p.add_argument("--xyz-night", action="store_true")
    p.add_argument("--xyz-artificial-light", type=float, default=1.0)
    p.add_argument("--xyz-sky-model", choices=("uniform", "nishita"), default="uniform")
    p.add_argument("--xyz-sky-strength", type=int, default=100)
    p.add_argument("--xyz-sky-air", type=int, default=100)
    p.add_argument("--xyz-sky-dust", type=int, default=100)
    p.add_argument("--xyz-sky-direction", nargs=3, type=float, default=(-0.48,-0.37,0.794))
    p.add_argument("--xyz-weather", choices=("clear", "cloudy", "fog", "rain", "snow"), default="clear")
    p.add_argument("--xyz-weather-intensity", type=int, default=50)
    p.add_argument("--xyz-weather-seed", type=int, default=1)
    p.add_argument("--xyz-fog-height-m", type=int, default=100)
    p.add_argument("--xyz-fog-visibility-m", type=int, default=160)
    p.add_argument("--xyz-weather-anisotropy", type=int, default=35)
    p.add_argument("--xyz-cloud-type", choices=("auto","cumulus","stratus","cirrus","cumulonimbus"), default="auto")
    return p.parse_args(sys.argv[sys.argv.index("--") + 1:])


def configure_advanced(scene, a, camera):
    """Apply only explicitly requested settings, then attest their actual RNA values."""
    if len(a.advanced_json) > 1024:
        raise ValueError("Invalid advanced renderer settings length")
    settings = json.loads(a.advanced_json)
    if type(settings) is not dict or set(settings) - {"bounces", "adaptive", "denoiser", "eevee_raytracing", "focus"}:
        raise ValueError("Invalid advanced renderer settings")
    actual = {}
    focus_report = None
    if a.engine == "cycles":
        if "eevee_raytracing" in settings:
            raise ValueError("Invalid Cycles advanced setting")
        c = scene.cycles
        if "bounces" in settings:
            b = settings["bounces"]
            names = {"max": "max_bounces", "diffuse":"diffuse_bounces", "glossy":"glossy_bounces",
                     "transmission":"transmission_bounces", "transparent":"transparent_max_bounces", "volume":"volume_bounces"}
            if type(b) is not dict or set(b) != set(names) or any(type(n) is not int or n < 0 or n > 64 for n in b.values()) or any(n > b["max"] for n in b.values()):
                raise ValueError("Invalid Cycles bounce settings")
            for key, prop in names.items():
                setattr(c, prop, b[key])
            actual["bounces"] = {key: getattr(c, prop) for key, prop in names.items()}
        if "adaptive" in settings:
            v = settings["adaptive"]
            if type(v) is not dict or set(v)-{"enabled","threshold_milli","min_samples"} or type(v.get("enabled")) is not bool:
                raise ValueError("Invalid adaptive settings")
            if not v["enabled"] and len(v) != 1:
                raise ValueError("Inactive adaptive settings")
            c.use_adaptive_sampling = v["enabled"]
            actual["adaptive"] = {"enabled": c.use_adaptive_sampling}
            if "threshold_milli" in v:
                threshold = v["threshold_milli"]
                if type(threshold) is not int or not 0 <= threshold <= 1000:
                    raise ValueError("Invalid adaptive threshold")
                c.adaptive_threshold = threshold/1000
                actual["adaptive"]["threshold_milli"] = round(c.adaptive_threshold*1000)
            if "min_samples" in v:
                minimum = v["min_samples"]
                if type(minimum) is not int or not 0 <= minimum <= a.samples:
                    raise ValueError("Invalid adaptive minimum")
                c.adaptive_min_samples = minimum
                actual["adaptive"]["min_samples"] = c.adaptive_min_samples
        if "denoiser" in settings:
            d = settings["denoiser"]
            if a.no_denoise or d not in ("oidn_cpu","optix") or d == "optix" and a.device != "optix":
                raise ValueError("Invalid explicit denoiser configuration")
            try:
                c.denoiser = "OPENIMAGEDENOISE" if d == "oidn_cpu" else "OPTIX"
                if d == "oidn_cpu":
                    c.denoising_use_gpu = False
                if c.denoiser != ("OPENIMAGEDENOISE" if d == "oidn_cpu" else "OPTIX") or d == "oidn_cpu" and c.denoising_use_gpu:
                    raise ValueError("denoiser RNA did not retain selection")
            except (TypeError, ValueError, RuntimeError, AttributeError) as exc:
                raise ValueError("Requested denoiser unavailable in this Blender build/device") from exc
            actual["denoiser"] = d
        if "focus" in settings:
            f=settings["focus"]
            if type(f) is not dict or set(f)-{"mode","height_m","aperture_cm"} or f.get("mode") not in ("ground","cloud","height"):
                raise ValueError("Invalid Cycles focus mode")
            mode=f["mode"]
            diameter=f.get("aperture_cm")
            if type(diameter) is not int or not 1<=diameter<=200000 or (mode=="height")!=("height_m" in f) or ("height_m" in f and (type(f["height_m"]) is not int or not -1000<=f["height_m"]<=20000)):
                raise ValueError("Invalid Cycles focus height or virtual aperture")
            if a.xyz_span is None or a.xyz_tilt!=0 or camera.data.type!="ORTHO":
                raise ValueError("Requested advanced setting unavailable: depth of field requires nadir XYZ")
            from weather_volume import source_reference
            _,scale,reference=source_reference(a.source)
            target=0.
            if mode=="height":
                target=f["height_m"]*scale
            elif mode=="cloud":
                # Actual volume box produced by weather worker; not a preset
                # guessed when no clouds are present. Only nadir is admitted.
                clouds=[o for o in scene.objects if o.type=="MESH" and o.name.startswith("RustMap actual cloud volume")]
                if not clouds:
                    raise ValueError("Requested advanced setting unavailable: cloud focus needs cloud geometry")
                zs=[(o.matrix_world@Vector(v)).z for o in clouds for v in o.bound_box]
                target=(min(zs)+max(zs))/2
            # Camera height may increase without changing ground pixel registration.
            # Cycles orthographic DOF keeps world XY and orthographic scale fixed.
            shift=max(0., target+max(camera.data.clip_start,1.)-camera.location.z)
            if shift:
                camera.location.z+=shift
                camera.data.clip_end+=shift
            dof=camera.data.dof
            dof.use_dof=True
            dof.focus_distance=camera.location.z-target
            projected_diameter=(diameter/100.)*scale
            dof.aperture_fstop=(camera.data.lens/1000.)/projected_diameter
            applied_diameter=round((camera.data.lens/1000.)/dof.aperture_fstop/scale*100)
            if not dof.use_dof or applied_diameter!=diameter or abs(dof.focus_distance-(camera.location.z-target))>max(0.01,abs(dof.focus_distance)*1e-6):
                raise ValueError("Requested advanced setting unavailable: Cycles DOF settings not retained")
            actual["focus"]={"mode":mode,"aperture_cm":applied_diameter}
            if mode=="height":actual["focus"]["height_m"]=f["height_m"]
            focus_report={"model":"native_cycles_orthographic_dof","reference_m":reference,"focus_height_source_relative_m":target/scale,
                          "focus_distance_projected_m":dof.focus_distance,"virtual_aperture_m":applied_diameter/100.,
                          "fstop":dof.aperture_fstop,"ortho_scale":camera.data.ortho_scale}
    elif a.engine == "eevee":
        if set(settings)-{"eevee_raytracing"}:
            raise ValueError("Invalid Eevee advanced settings")
        if "eevee_raytracing" in settings:
            v=settings["eevee_raytracing"]
            if type(v) is not bool:
                raise ValueError("Invalid Eevee ray tracing setting")
            # Eevee Next exposes screen-space ray tracing only on compatible
            # Blender versions. Do not silently drop it on another build.
            if bpy.app.version < (4,2,0) or not hasattr(scene.eevee,"use_raytracing"):
                raise ValueError("Requested advanced setting unavailable: Eevee Next ray tracing")
            scene.eevee.use_raytracing = v
            actual["eevee_raytracing"] = scene.eevee.use_raytracing
    if actual != settings:
        raise ValueError("Requested advanced setting unavailable: Blender did not retain the exact setting")
    return actual,focus_report

def configure_device(scene, engine, device):
    if engine == "eevee":
        if device != "auto":
            raise ValueError("EEVEE uses the host graphics backend; select device auto")
        # Blender 4.3 background mode does not expose gpu.platform before render.
        return {"selection": "auto; graphics driver selected by EEVEE",
                "physical_gpu_verified": False}
    if device == "cpu":
        scene.cycles.device = "CPU"
        return {"selection": "cpu"}
    if device == "auto":
        raise ValueError("Select CPU or an explicit Cycles compute device")
    prefs = bpy.context.preferences.addons["cycles"].preferences
    try:
        prefs.compute_device_type = device.upper()
        prefs.refresh_devices()
    except (TypeError, RuntimeError) as exc:
        raise RuntimeError(f"Requested Cycles {device}: unsupported device backend in this Blender build; no CPU fallback") from exc
    devices = [d for d in prefs.devices if d.type == device.upper()]
    if not devices:
        raise RuntimeError(f"Requested Cycles {device}: no matching device found; no CPU fallback")
    for d in prefs.devices:
        d.use = d.type == device.upper()
    scene.cycles.device = "GPU"
    return {"selection": device, "devices": [d.name for d in devices]}



# Only classified native GLB ground polygons receive this optional material
# enhancement. Source geometry, measured imagery, mapped trees, leaf alpha
# cutouts, roofs and water are not altered. World-aligned shader coordinates
# restore the detail previously lost when a whole viewport was baked into
# the single 258px glTF canopy/ground reflectance texture.
GROUND_STYLES = {
    # (fixed projected scale ladder, dark/light albedo multipliers, bump)
    "forest": ((6, 18, 54, 162, 486, 1458), (0.24, 0.30, 0.22), (0.98, 1.0, 0.92), 0.65),
    "grass/meadow": ((0.8, 2.4, 7.2, 21.6, 64.8, 194.4, 583.2, 1749.6), (0.46, 0.55, 0.39), (1.0, 0.99, 0.88), 0.12),
    "scrub/heath": ((2, 6, 18, 54, 162, 486, 1458), (0.34, 0.40, 0.28), (1.0, 0.99, 0.88), 0.25),
    "sand/beach": ((1, 3, 9, 27, 81, 243, 729, 2187), (0.66, 0.61, 0.51), (1.0, 0.99, 0.95), 0.08),
    "bare rock/scree": ((1, 3, 9, 27, 81, 243, 729, 2187), (0.43, 0.44, 0.43), (1.0, 0.99, 0.96), 0.18),
    "agricultural land": ((2, 6, 18, 54, 162, 486, 1458), (0.38, 0.34, 0.27), (1.0, 0.98, 0.91), 0.11),
    "bare soil": ((0.8, 2.4, 7.2, 21.6, 64.8, 194.4, 583.2, 1749.6), (0.34, 0.30, 0.26), (1.0, 0.98, 0.91), 0.11),
    "wetland": ((2, 6, 18, 54, 162, 486, 1458), (0.35, 0.40, 0.36), (0.98, 1.0, 0.90), 0.08),
    "unclassified backdrop": ((3, 9, 27, 81, 243, 729, 2187), (0.68, 0.65, 0.61), (1.0, 0.99, 0.95), 0.06),
    "settlement ground": ((2, 6, 18, 54, 162, 486, 1458), (0.66, 0.65, 0.62), (1.0, 0.99, 0.96), 0.06),
}
# Ground material mean (linear RGB multiplier of the authored paint) and
# residual contrast at distant footprints. Unknown background is deliberately
# neutral: there is no evidence for vegetation/crop boundaries in unmapped
# space. Settlement and actual mapped surface categories remain distinct.
GROUND_MACRO = {
    "forest": ((.49,.57,.45),.30),
    "grass/meadow": ((.73,.80,.62),.32),
    "scrub/heath": ((.68,.74,.57),.28),
    "sand/beach": ((.92,.88,.80),.20),
    "bare rock/scree": ((.79,.79,.78),.28),
    "agricultural land": ((.72,.80,.55),.26),
    "bare soil": ((.68,.59,.48),.25),
    "wetland": ((.59,.70,.57),.23),
    "unclassified backdrop": ((.78,.78,.76),.08),
    "settlement ground": ((.73,.76,.78),.13),
}


def ground_appearance(profile, footprint):
    """Keep fine textures resolvable; fade their contrast rather than enlarge
    a microscopic texture into high-amplitude, fake kilometre-wide clouds."""
    _,dark,light,_=GROUND_STYLES[profile]
    mean,minimum=GROUND_MACRO[profile]
    t=max(0.,min(1.,(footprint-4.)/28.))
    fine=1.-t*t*(3.-2.*t)
    strength=minimum+(1.-minimum)*fine
    # Preserve the detailed native material endpoints near the surface.
    # At distant zooms converge toward a class-specific subdued mean.
    def endpoint(end):
        return tuple(max(0.,min(1.25,mean[i]+(end[i]-mean[i])*strength)) for i in range(3))
    return endpoint(dark),endpoint(light),strength,fine


GROUND_PHOTOS = {
    "grass/meadow": ("grass-rock.jpg", 16.0),
    "scrub/heath": ("grass-rock.jpg", 16.0),
    "bare soil": ("forest-ground.jpg", 8.0),
    "agricultural land": ("forest-ground.jpg", 8.0),
}


def projected_ground_bounds(source):
    """Read only the native binary GLB's bounded metadata (no external URI)."""
    with Path(source).open("rb") as f:
        header = f.read(20)
        if len(header) != 20:
            raise ValueError("Invalid projected ground GLB header")
        magic, version, total, size, chunk = struct.unpack("<4sIII4s", header)
        if magic != b"glTF" or version != 2 or total != Path(source).stat().st_size or chunk != b"JSON" or size > min(32 * 1024 * 1024, total - 20):
            raise ValueError("Invalid projected ground GLB metadata")
        document = json.loads(f.read(size))
    projection = document.get("extras", {}).get("rustmapProjectedTile", {})
    bounds = projection.get("sourceBounds")
    if (projection.get("crs") != "EPSG:3857" or not isinstance(bounds, list) or len(bounds) != 4
            or not all(isinstance(v, (int, float)) and math.isfinite(v) for v in bounds)
            or not bounds[0] < bounds[2] or not bounds[1] < bounds[3]):
        raise ValueError("Missing or invalid projected ground texture coordinates")
    return bounds


def ground_scale_pair(scales, footprint):
    """Crossfade adjacent fixed sizes; no fine detail below visible pixels."""
    if scales[0] >= footprint * 6:
        return [(scales[0], 1.0)]
    target = footprint * 6
    for lower, upper in zip(scales, scales[1:]):
        if target <= upper:
            w = math.log(target / lower) / math.log(upper / lower)
            w = max(0.0, min(1.0, w))
            # Easing makes transitions continuous across render zooms.
            w = w * w * (3 - 2 * w)
            return [(s, wgt) for s, wgt in ((lower, 1-w), (upper, w)) if wgt > 1e-6]
    return [(scales[-1], 1.0)]


def ground_uv_transform(bounds, repeat, periodic=False):
    # glTF texture uses a 1px gutter and 256px interior. Blender reverses
    # glTF's vertical UV; v=1-(1+(north-y)/dy)/258. Reconstruct the original
    # EPSG:3857 position even after non-nadir camera-space geometry shear.
    w, s, e, n = bounds
    dx, dy = (e-w)/256, (n-s)/256
    origin = (w-dx, s-dy)
    offset = tuple((v % repeat if periodic else v)/repeat for v in origin)
    return (dx*258/repeat, dy*258/repeat, 0), (*offset, 0)


def enhance_projected_ground(meshes, source, span, size):
    # Use only recognized material extras actually imported on source meshes.
    targets = {}
    for obj in meshes:
        for material in obj.data.materials:
            if material is None or not material.use_nodes:
                continue
            profile = "forest" if material.get("rustmapSyntheticCanopy") is True else material.get("rustmapSyntheticGround")
            if isinstance(profile, str) and profile in GROUND_STYLES:
                targets[material.name] = (material, profile)
    if not targets:
        return {"mode": "original_glb", "classified_materials": 0}
    bounds = projected_ground_bounds(source)
    footprint = span / size
    images = {}
    reports = {}
    for material, profile in targets.values():
        scales, _, _, bump_strength = GROUND_STYLES[profile]
        dark, light, macro_strength, fine_detail = ground_appearance(profile, footprint)
        weights = ground_scale_pair(scales, footprint)
        tree = material.node_tree
        nodes, links = tree.nodes, tree.links
        bsdfs = [node for node in nodes if node.type == "BSDF_PRINCIPLED"]
        if len(bsdfs) != 1:
            raise ValueError("Expected one native classified ground BSDF")
        bsdf = bsdfs[0]
        base = bsdf.inputs["Base Color"]
        if len(base.links) != 1:
            raise ValueError("Missing native classified ground reflectance")
        original = base.links[0].from_socket
        uv = nodes.new("ShaderNodeTexCoord").outputs["UV"]

        def coord(repeat, periodic=False):
            scale, offset = ground_uv_transform(bounds, repeat, periodic)
            mul = nodes.new("ShaderNodeVectorMath")
            mul.operation = "MULTIPLY"
            links.new(uv, mul.inputs[0])
            mul.inputs[1].default_value = scale
            add = nodes.new("ShaderNodeVectorMath")
            add.operation = "ADD"
            links.new(mul.outputs["Vector"], add.inputs[0])
            add.inputs[1].default_value = offset
            return add.outputs["Vector"]

        def math_node(op, a, b):
            node = nodes.new("ShaderNodeMath")
            node.operation = op
            for i, v in enumerate((a,b)):
                if isinstance(v, (int,float)):
                    node.inputs[i].default_value = v
                else:
                    links.new(v, node.inputs[i])
            return node.outputs[0]

        fac = None
        for scale, weight in weights:
            # Rounded, overlapping crown optical clumps (not tree positions).
            # Other ground classes use smooth fractal albedo, never patch
            # geometry or a supposed observed soil/crop boundary.
            if profile == "forest":
                noise = nodes.new("ShaderNodeTexVoronoi")
                noise.voronoi_dimensions = "2D"
                noise.feature = "F1"
                noise.distance = "EUCLIDEAN"
                field = noise.outputs["Distance"]
            else:
                noise = nodes.new("ShaderNodeTexNoise")
                noise.noise_dimensions = "2D"
                noise.inputs["Detail"].default_value = 1.5
                noise.inputs["Roughness"].default_value = 0.55
                field = noise.outputs["Fac"]
            noise.inputs["Scale"].default_value = 1.0
            links.new(coord(scale), noise.inputs["Vector"])
            weighted = math_node("MULTIPLY", field, weight)
            fac = weighted if fac is None else math_node("ADD", fac, weighted)

        ramp = nodes.new("ShaderNodeValToRGB")
        ramp.color_ramp.interpolation = "EASE"
        ends = ramp.color_ramp.elements
        if profile == "forest":
            ends[0].position, ends[0].color = 0.23, (*light, 1)
            ends[1].position, ends[1].color = 0.65, (*dark, 1)
        else:
            ends[0].position, ends[0].color = 0.29, (*dark, 1)
            ends[1].position, ends[1].color = 0.71, (*light, 1)
        links.new(fac, ramp.inputs["Fac"])
        tint = nodes.new("ShaderNodeMixRGB")
        tint.blend_type = "MULTIPLY"
        tint.inputs[0].default_value = 1.0
        links.new(original, tint.inputs[1])
        links.new(ramp.outputs["Color"], tint.inputs[2])
        color = tint.outputs["Color"]

        asset_used = None
        photo_status = "not_applicable"
        photo = GROUND_PHOTOS.get(profile)
        if photo:
            filename, period = photo
            # Fixed trusted CC0 derivative staged by the Rust worker, never
            # a URL or arbitrary input path. At distant zoom its detail fades.
            path = Path(__file__).with_name(filename)
            f = max(0.0, min(1.0, (0.48 - footprint / period) / 0.28))
            influence = 0.28*f*f*(3-2*f)
            photo_status = "footprint_filtered" if influence <= 0.001 else "unavailable"
            if path.is_file() and influence > 0.001:
                if filename not in images:
                    images[filename] = bpy.data.images.load(str(path), check_existing=True)
                tex = nodes.new("ShaderNodeTexImage")
                tex.image = images[filename]
                tex.extension = "REPEAT"
                tex.interpolation = "Linear"
                links.new(coord(period, periodic=True), tex.inputs["Vector"])
                bw = nodes.new("ShaderNodeRGBToBW")
                links.new(tex.outputs["Color"], bw.inputs["Color"])
                # Only a lightness multiplier, preserving the original
                # classified/seasonal tint rather than replacing it with a
                # repeated ground photo from another location.
                factor = math_node("ADD", math_node("MULTIPLY", bw.outputs[0], 1.3), 0.60)
                mix = nodes.new("ShaderNodeMixRGB")
                mix.blend_type = "MULTIPLY"
                mix.inputs[0].default_value = influence
                links.new(color, mix.inputs[1])
                links.new(factor, mix.inputs[2])
                color = mix.outputs["Color"]
                asset_used = filename
                photo_status = "bundled_cc0"
        links.new(color, base)

        # A shading normal only: no displaced/made-up DEM, height or silhouette.
        authored_normal = material.get("rustmapPbrNormalStrength", 0.5)
        if not isinstance(authored_normal, (int, float)) or not math.isfinite(authored_normal) or not 0 <= authored_normal <= 4:
            raise ValueError("Invalid native ground normal-strength")
        if authored_normal > 0 and fine_detail > 0.001:
            bump = nodes.new("ShaderNodeBump")
            bump.inputs["Strength"].default_value = 0.24
            bump.inputs["Distance"].default_value = bump_strength * authored_normal / 0.5 * fine_detail
            links.new(fac, bump.inputs["Height"])
            normal = bsdf.inputs["Normal"]
            if normal.is_linked:
                links.new(normal.links[0].from_socket, bump.inputs["Normal"])
            links.new(bump.outputs["Normal"], normal)
        report = reports.setdefault(profile, {"materials": 0, "projected_scales_m": [scale for scale, _ in weights],
                                               "source_asset": asset_used, "source_asset_status": photo_status,
                                               "optical_contrast_fraction": macro_strength, "bump_detail_fraction": fine_detail,
                                               "albedo_base": "raw_vertex_paint" if material.get("rustmapProjectedGroundBase")=="vertex-linear" else "legacy_prebaked_ground",
                                               "normal_strength_range": [authored_normal, authored_normal]})
        report["materials"] += 1
        report["normal_strength_range"][0] = min(report["normal_strength_range"][0], authored_normal)
        report["normal_strength_range"][1] = max(report["normal_strength_range"][1], authored_normal)
    return {"mode": "mapped-ground-procedural-optical-not-measured", "classified_materials": len(targets),
            "projected_footprint_m": footprint, "profiles": reports}


def configure_xyz_sky(scene, background, affine, args):
    """Fixed directional environment, separate from direct Sun and weather volumes.

    Shader vectors use the source ENU frame, not the deformed map camera.
    Source direction rotates Nishita around +Z; Blender's zero is +Y.
    """
    report = {"model": "uniform", "sun_disc": False, "reason": "selected"}
    if args.xyz_sky_model != "nishita":
        return report
    if args.xyz_night:
        report["reason"] = "night_preserves_dark_sky"
        return report
    if args.engine != "cycles":
        raise ValueError("Nishita sky is supported by Cycles only")
    if not (0 <= args.xyz_sky_strength <= 200 and 0 <= args.xyz_sky_air <= 200
            and 0 <= args.xyz_sky_dust <= 1000):
        raise ValueError("Invalid sky strength or atmospheric density")
    direction = Vector(args.xyz_sky_direction).normalized()
    if direction.length == 0 or direction.z < 0:
        raise ValueError("Invalid sky sun direction")
    tree = scene.world.node_tree
    sky = tree.nodes.new("ShaderNodeTexSky")
    # Blender 4.x algorithm; 5.x renamed the single-scattering model.
    models = {v.identifier for v in sky.bl_rna.properties["sky_type"].enum_items}
    sky.sky_type = "NISHITA" if "NISHITA" in models else "SINGLE_SCATTERING"
    sky.sun_disc = False  # Existing SUN object supplies all direct solar light.
    sky.sun_elevation = math.asin(max(-1., min(1., direction.z)))
    rotation = (math.atan2(direction.y, direction.x) - math.pi / 2) % (2 * math.pi)
    sky.sun_rotation = rotation
    sky.air_density = args.xyz_sky_air / 100
    sky.dust_density = args.xyz_sky_dust / 100
    sky.altitude = 0  # Synthetic atmosphere, no inferred actual sensor altitude.
    # Inverse linear affine for tilt; explicit direction prevents following
    # camera azimuth and preserves geographical light/reflection orientation.
    coord = tree.nodes.new("ShaderNodeTexCoord")
    source = coord.outputs["Normal"]
    matrix = affine.to_3x3().inverted()
    rows = []
    for row in matrix:
        dot = tree.nodes.new("ShaderNodeVectorMath")
        dot.operation = "DOT_PRODUCT"
        tree.links.new(source, dot.inputs[0])
        dot.inputs[1].default_value = -row  # World Normal points back along the incoming ray.
        rows.append(dot.outputs["Value"])
    combine = tree.nodes.new("ShaderNodeCombineXYZ")
    for value, channel in zip(rows, ("X", "Y", "Z")):
        tree.links.new(value, combine.inputs[channel])
    unit = tree.nodes.new("ShaderNodeVectorMath")
    unit.operation = "NORMALIZE"
    tree.links.new(combine.outputs["Vector"], unit.inputs[0])
    tree.links.new(unit.outputs["Vector"], sky.inputs["Vector"])
    tree.links.new(sky.outputs["Color"], background.inputs["Color"])
    # Nishita models daylight with a large radiance range; fixed art-directed
    # scale allows the existing exposure/ambient controls to remain useful.
    background.inputs["Strength"].default_value = args.xyz_ambient * 0.1 * args.xyz_sky_strength / 100
    return {"model": "nishita", "sun_disc": False, "synthetic": True,
            "sun_enu": list(direction), "sun_elevation_deg": math.degrees(sky.sun_elevation), "nishita_rotation_deg": math.degrees(sky.sun_rotation),
            "sun_azimuth_deg": math.degrees(math.atan2(direction.x, direction.y)) % 360,
            "air": args.xyz_sky_air, "dust": args.xyz_sky_dust,
            "strength": args.xyz_sky_strength, "world_strength": background.inputs["Strength"].default_value}


def main():
    a = arguments()
    started = time.monotonic()
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.engine = "CYCLES" if a.engine == "cycles" else "BLENDER_EEVEE_NEXT"
    device = configure_device(scene, a.engine, a.device)
    # Check GPU availability before importing a large GLB. The private
    # marker survives an expensive import or render being cancelled.
    Path(a.output + ".device.json").write_text(json.dumps(device) + "\n")
    if not (a.xyz_span is not None and a.xyz_empty):
        bpy.ops.import_scene.gltf(filepath=a.source)
    scene = bpy.context.scene
    meshes = [o for o in scene.objects if o.type == "MESH"]
    if not meshes and not (a.xyz_span is not None and a.xyz_empty):
        raise ValueError("No mesh geometry in GLB")
    forest_report = {"mode": "original_glb"}
    if a.xyz_span is not None:
        # Fixed projected local coordinates, identical to RustMap project():
        # q.xy = p.xy - camera_horizontal * p.z * tan(tilt).
        # Preserve its visibility ordering in q.z. This inverse ground
        # foreshortening is an affine camera-space deformation, not a physical
        # perspective camera; shading at nonzero tilt is approximate.
        if not math.isfinite(a.xyz_span) or a.xyz_span <= 0 or not 0 <= a.xyz_tilt <= 60 or not 0 <= a.xyz_azimuth < 360:
            raise ValueError("Invalid projected XYZ camera")
        t, az = math.radians(a.xyz_tilt), math.radians(a.xyz_azimuth)
        e,n = math.sin(az),math.cos(az)
        affine = Matrix(((1,0,-e*math.tan(t),0),(0,1,-n*math.tan(t),0),
                         (e*math.sin(t),n*math.sin(t),math.cos(t),0),(0,0,0,1)))
        if not a.xyz_empty:
            sys.path.insert(0,str(Path(__file__).parent))
            from forest_proxies import add_physical_forest
            forest_report = add_physical_forest(meshes, a.source, affine, a.xyz_span/a.size)
        # At nadir the affine matrix is identity. Keep object transforms and
        # shared mesh data; applying every vertex in CPU memory is needless.
        if a.xyz_tilt != 0:
            for obj in meshes:
                if obj.data.users > 1:
                    obj.data = obj.data.copy()
                obj.data.transform(affine @ obj.matrix_world)
                obj.parent = None
                obj.matrix_world = Matrix.Identity(4)
                obj.data.update()
        bpy.context.view_layer.update()
    ground_detail = (enhance_projected_ground(meshes, a.source, a.xyz_span, a.size)
                     if a.xyz_span is not None and not a.xyz_empty else {"mode": "original_glb", "classified_materials": 0})
    water_report = {"mode": "original_glb"}
    if a.xyz_span is not None and not a.xyz_empty:
        sys.path.insert(0,str(Path(__file__).parent))
        from water_material import enhance_projected_water
        water_report = enhance_projected_water(a.source,a.xyz_span,a.size,a.xyz_tilt,a.xyz_azimuth)
    bounds = [o.matrix_world @ Vector(v) for o in meshes for v in o.bound_box]
    if not bounds:
        bounds = [Vector((-a.xyz_span/2,-a.xyz_span/2,0)),Vector((a.xyz_span/2,a.xyz_span/2,0))]
    lo = Vector(tuple(min(v[i] for v in bounds) for i in range(3)))
    hi = Vector(tuple(max(v[i] for v in bounds) for i in range(3)))
    center = (lo + hi) / 2
    span = max(hi[i] - lo[i] for i in range(3))
    if not span > 0:
        raise ValueError("Empty scene bounds")
    direction = Vector((0, 0, 1) if a.view == "nadir" else (0.25, -0.5, 1)).normalized()
    if a.xyz_span is not None:
        center = Vector((0,0,0))
        direction = Vector((0,0,1))
        span = max(a.xyz_span, max(abs(v[2]) for v in bounds) * 2)
    bpy.ops.object.camera_add(location=center + direction * span * 2)
    camera = bpy.context.object
    camera.rotation_euler = (0,0,0) if a.xyz_span is not None else (-direction).to_track_quat("-Z", "Y").to_euler()
    camera.data.type = "ORTHO"
    camera.data.clip_start = max(span / 100000, 0.001)
    camera.data.clip_end = span * 10
    scene.camera = camera
    bpy.context.view_layer.update()
    inv = camera.matrix_world.inverted()
    projected = [inv @ v for v in bounds]
    camera.data.ortho_scale = max(max(v[i] for v in projected) - min(v[i] for v in projected)
                                 for i in (0, 1)) * 1.05
    if a.xyz_span is not None:
        camera.data.ortho_scale = a.xyz_span
    bpy.ops.object.light_add(type="SUN", location=center + Vector((1, -1, 2)) * span)
    sun = bpy.context.object
    sun.rotation_euler = Vector((-0.45, 0.35, -1)).to_track_quat("-Z", "Y").to_euler()
    sun.data.energy = 3.0
    if a.xyz_span is not None:
        sun.rotation_euler = (-(affine.to_3x3()@Vector(a.xyz_sun)).normalized()).to_track_quat("-Z","Y").to_euler()
        sun.data.energy = a.xyz_energy
        sun.data.color = a.xyz_sun_color
    sun.data.angle = a.xyz_sun_angle if a.xyz_span is not None else 0.035
    scene.world = bpy.data.worlds.new("RustMap experiment sky")
    scene.world.use_nodes = True
    bg = scene.world.node_tree.nodes.get("Background")
    bg.inputs["Color"].default_value = (0.45, 0.55, 0.70, 1.0)
    bg.inputs["Strength"].default_value = a.xyz_ambient if a.xyz_span is not None else 0.5
    if a.xyz_span is not None:
        bg.inputs["Color"].default_value = (*a.xyz_ambient_color,1)
        scene.render.film_transparent = True
        scene.render.image_settings.color_mode = "RGBA"
    sky_report = configure_xyz_sky(scene, bg, affine, a) if a.xyz_span is not None else {"model": "uniform"}
    if a.engine == "cycles":
        scene.cycles.samples = a.samples
        scene.cycles.use_denoising = not a.no_denoise
    else:
        scene.eevee.taa_render_samples = a.samples
    effective_samples = scene.cycles.samples if a.engine == "cycles" else scene.eevee.taa_render_samples
    if effective_samples != a.samples:
        raise ValueError("Requested advanced setting unavailable: sample count not retained")
    night_report = {"mode": "off", "window_faces": 0, "entrance_faces": 0, "street_lamps": 0, "vehicle_headlights": 0, "vehicle_headlight_faces": 0, "vehicle_taillight_faces": 0}
    if a.xyz_span is not None and a.xyz_night and not a.xyz_empty and a.xyz_artificial_light > 0:
        sys.path.insert(0, str(Path(__file__).parent))
        from night_lighting import apply
        night_report = apply(meshes, a.source, affine, a.xyz_night, a.xyz_artificial_light)
    weather_report = {"mode": "clear", "volume_objects": 0}
    if a.xyz_span is not None and a.xyz_weather != "clear" and a.xyz_weather_intensity != 0:
        sys.path.insert(0, str(Path(__file__).parent))
        from weather_volume import add_weather
        weather_report = add_weather(scene, camera, a.source, affine, a.xyz_span,
                                     a.xyz_sun, a.xyz_tilt, a.xyz_weather,
                                     a.xyz_weather_intensity, a.xyz_cloud_type,
                                     a.xyz_weather_seed, lo.z, a.xyz_fog_height_m,
                                     a.xyz_fog_visibility_m, a.xyz_weather_anisotropy)
    sys.path.insert(0,str(Path(__file__).parent))
    advanced_report,focus_report = configure_advanced(scene, a, camera)
    scene.render.resolution_x = a.size
    scene.render.resolution_y = a.size
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "PNG"
    scene.render.filepath = a.output
    scene.view_settings.view_transform = "AgX"
    source_meshes = {o.data.as_pointer(): o.data for o in meshes}
    metadata = {"engine": a.engine, "device": device, "blender": bpy.app.version_string,
                "size": a.size, "samples": effective_samples, "advanced": advanced_report, "focus_effective":focus_report,
                "denoise": a.engine == "cycles" and scene.cycles.use_denoising,
                "mesh_objects": len(meshes), "unique_meshes": len(source_meshes),
                "source_faces": sum(len(o.data.polygons) for o in meshes),
                "unique_mesh_faces": sum(len(data.polygons) for data in source_meshes.values()),
                "unique_mesh_vertices": sum(len(data.vertices) for data in source_meshes.values()),
                "camera": {"view": a.view, "location": list(camera.location),
                           "rotation": list(camera.rotation_euler), "ortho_scale": camera.data.ortho_scale},
                "source_bounds": [list(lo), list(hi)], "ground_material_detail": ground_detail, "water": water_report, "physical_forest": forest_report, "weather_volume": weather_report, "night_lighting": night_report, "sky": sky_report}
    if a.xyz_span is not None:
        metadata["xyz_projection"] = {"crs":"EPSG:3857","span":a.xyz_span,"tilt":a.xyz_tilt,"azimuth":a.xyz_azimuth}
    before = time.monotonic()
    bpy.ops.render.render(write_still=True)
    metadata["render_seconds"] = time.monotonic() - before
    metadata["total_seconds"] = time.monotonic() - started
    Path(a.output + ".json").write_text(json.dumps(metadata, indent=2) + "\n")


if __name__ == "__main__":
    main()
