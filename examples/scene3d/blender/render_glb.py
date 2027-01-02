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
    p.add_argument("--xyz-weather", choices=("clear", "cloudy", "fog", "rain", "snow"), default="clear")
    p.add_argument("--xyz-weather-intensity", type=int, default=50)
    p.add_argument("--xyz-weather-seed", type=int, default=1)
    p.add_argument("--xyz-cloud-type", choices=("auto","cumulus","stratus","cirrus","cumulonimbus"), default="auto")
    return p.parse_args(sys.argv[sys.argv.index("--") + 1:])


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
        scales, dark, light, bump_strength = GROUND_STYLES[profile]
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
        if authored_normal > 0:
            bump = nodes.new("ShaderNodeBump")
            bump.inputs["Strength"].default_value = 0.24
            bump.inputs["Distance"].default_value = bump_strength * authored_normal / 0.5
            links.new(fac, bump.inputs["Height"])
            normal = bsdf.inputs["Normal"]
            if normal.is_linked:
                links.new(normal.links[0].from_socket, bump.inputs["Normal"])
            links.new(bump.outputs["Normal"], normal)
        report = reports.setdefault(profile, {"materials": 0, "projected_scales_m": [scale for scale, _ in weights],
                                               "source_asset": asset_used, "source_asset_status": photo_status,
                                               "normal_strength_range": [authored_normal, authored_normal]})
        report["materials"] += 1
        report["normal_strength_range"][0] = min(report["normal_strength_range"][0], authored_normal)
        report["normal_strength_range"][1] = max(report["normal_strength_range"][1], authored_normal)
    return {"mode": "mapped-ground-procedural-optical-not-measured", "classified_materials": len(targets),
            "projected_footprint_m": footprint, "profiles": reports}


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
        if not math.isfinite(a.xyz_span) or a.xyz_span <= 0 or a.xyz_tilt not in (0,30,45,60) or a.xyz_azimuth not in range(0,360,45):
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
        sun.rotation_euler = (-Vector(a.xyz_sun)).to_track_quat("-Z","Y").to_euler()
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
    if a.engine == "cycles":
        scene.cycles.samples = a.samples
        scene.cycles.use_denoising = not a.no_denoise
    else:
        scene.eevee.taa_render_samples = a.samples
    weather_report = {"mode": "clear", "volume_objects": 0}
    if a.xyz_span is not None and a.xyz_weather != "clear" and a.xyz_weather_intensity != 0:
        sys.path.insert(0, str(Path(__file__).parent))
        from weather_volume import add_weather
        weather_report = add_weather(scene, camera, a.source, affine, a.xyz_span,
                                     a.xyz_sun, a.xyz_tilt, a.xyz_weather,
                                     a.xyz_weather_intensity, a.xyz_cloud_type,
                                     a.xyz_weather_seed, lo.z)
    scene.render.resolution_x = a.size
    scene.render.resolution_y = a.size
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "PNG"
    scene.render.filepath = a.output
    scene.view_settings.view_transform = "AgX"
    source_meshes = {o.data.as_pointer(): o.data for o in meshes}
    metadata = {"engine": a.engine, "device": device, "blender": bpy.app.version_string,
                "size": a.size, "samples": a.samples,
                "denoise": a.engine == "cycles" and not a.no_denoise,
                "mesh_objects": len(meshes), "unique_meshes": len(source_meshes),
                "source_faces": sum(len(o.data.polygons) for o in meshes),
                "unique_mesh_faces": sum(len(data.polygons) for data in source_meshes.values()),
                "unique_mesh_vertices": sum(len(data.vertices) for data in source_meshes.values()),
                "camera": {"view": a.view, "location": list(camera.location),
                           "rotation": list(camera.rotation_euler), "ortho_scale": camera.data.ortho_scale},
                "source_bounds": [list(lo), list(hi)], "ground_material_detail": ground_detail, "water": water_report, "physical_forest": forest_report, "weather_volume": weather_report}
    if a.xyz_span is not None:
        metadata["xyz_projection"] = {"crs":"EPSG:3857","span":a.xyz_span,"tilt":a.xyz_tilt,"azimuth":a.xyz_azimuth}
    before = time.monotonic()
    bpy.ops.render.render(write_still=True)
    metadata["render_seconds"] = time.monotonic() - before
    metadata["total_seconds"] = time.monotonic() - started
    Path(a.output + ".json").write_text(json.dumps(metadata, indent=2) + "\n")


if __name__ == "__main__":
    main()
