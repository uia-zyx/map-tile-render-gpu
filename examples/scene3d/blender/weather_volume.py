"""Finite, world-registered procedural participating media for Blender.

These are illustrative weather scenarios, not weather observations.
Horizontal coordinates are EPSG:3857; vertical distances are physical metres
above either local ground (fog) or the source vertical datum (cloud profiles),
converted using the centre latitude. Density is inverse projected metres. Closed mesh boundaries
contain actual volume shaders; there is no painted cloud or screen overlay.
"""
import json
import math
import random
import struct
import mmap
import numpy as np
from pathlib import Path

import bpy
from mathutils import Matrix, Vector
from mathutils.bvhtree import BVHTree

# base/top metres, major horizontal/vertical noise size, detail scale, shape
# threshold bias, extinction per physical metre.
PROFILES = {
    "auto": (500., 4600., 6400., 1800., 1700., 0.00, 0.0031),
    "cumulus": (650., 3300., 4800., 1400., 1100., 0.00, 0.0038),
    "stratus": (220., 1100., 14500., 430., 2500., -0.07, 0.0032),
    "cirrus": (5200., 8500., 17500., 760., 2600., 0.03, 0.0011),
    "cumulonimbus": (450., 6500., 8200., 2600., 1900., -0.07, 0.0040),
}
RADIUS = 6378137.0


def source_reference(source, with_metadata=False):
    """Use the core footprint, not the geometry fetch/overscan footprint."""
    path = Path(source)
    with path.open("rb") as f:
        header = f.read(20)
        if len(header) != 20:
            raise ValueError("Invalid projected GLB header")
        magic, version, total, size, kind = struct.unpack("<4sIII4s", header)
        if (magic != b"glTF" or version != 2 or total != path.stat().st_size
                or kind != b"JSON" or size > min(32 * 1024 * 1024, total - 20)):
            raise ValueError("Invalid projected GLB metadata")
        gltf = json.loads(f.read(size))
        extras = gltf.get("extras", {})
        binary_start = 20 + size + 8
    projection = extras.get("rustmapProjectedTile", {})
    b = projection.get("bounds")
    h = extras.get("referenceMetres")
    if (projection.get("crs") != "EPSG:3857" or not isinstance(b, list) or len(b) != 4
            or not all(isinstance(v, (int, float)) and math.isfinite(v) for v in b)
            or not b[0] < b[2] or not b[1] < b[3]
            or not isinstance(h, (int, float)) or not math.isfinite(h)):
        raise ValueError("Missing or invalid projected weather coordinates")
    origin = ((b[0]+b[2])/2., (b[1]+b[3])/2.)
    scale = math.cosh(origin[1]/RADIUS)
    return (origin, scale, h, gltf, binary_start) if with_metadata else (origin, scale, h)


def _box(name, radius, bottom, top, affine, material):
    # Bake exactly the imported geometry's affine. Assigning a shear to
    # obj.matrix_world decomposes it into rotation/scale and loses its
    # shear. Field sampling explicitly inverts the baked affine instead.
    verts = [affine @ Vector((x,y,z)) for z in (bottom,top) for y in (-radius,radius) for x in (-radius,radius)]
    faces = [(0,2,3,1), (4,5,7,6), (0,1,5,4), (2,6,7,3), (0,4,6,2), (1,3,7,5)]
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(verts, [], faces)
    mesh.update()
    obj = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(obj)
    mesh.materials.append(material)
    return obj


class Field:
    def __init__(self, name, origin, scale, seed, color, anisotropy, affine):
        self.origin, self.scale, self.seed = origin, scale, seed
        self.material = bpy.data.materials.new(name)
        self.material.use_nodes = True
        tree = self.material.node_tree
        self.nodes, self.links = tree.nodes, tree.links
        self.nodes.clear()
        self.output = self.nodes.new("ShaderNodeOutputMaterial")
        self.volume = self.nodes.new("ShaderNodeVolumePrincipled")
        self.volume.inputs["Color"].default_value = (*color, 1)
        self.volume.inputs["Anisotropy"].default_value = anisotropy
        self.volume.inputs["Density Attribute"].default_value = ""
        self.links.new(self.volume.outputs["Volume"], self.output.inputs["Volume"])
        self.coord = self.nodes.new("ShaderNodeTexCoord").outputs["Object"]
        if affine != Matrix.Identity(4):
            inverse = affine.inverted()
            combine = self.nodes.new("ShaderNodeCombineXYZ")
            for axis, key in enumerate(("X","Y","Z")):
                dot = self.nodes.new("ShaderNodeVectorMath")
                dot.operation = "DOT_PRODUCT"
                self.links.new(self.coord, dot.inputs[0])
                dot.inputs[1].default_value = tuple(inverse[axis][i] for i in range(3))
                self.links.new(self.math("ADD", dot.outputs["Value"], float(inverse[axis][3])), combine.inputs[key])
            self.coord = combine.outputs["Vector"]
        separate = self.nodes.new("ShaderNodeSeparateXYZ")
        self.links.new(self.coord, separate.inputs["Vector"])
        self.z = self.math("DIVIDE", separate.outputs["Z"], scale)
        self.material.cycles.volume_sampling = "MULTIPLE_IMPORTANCE"

    def set(self, socket, value):
        if isinstance(value, (int,float,tuple)):
            socket.default_value = value
        else:
            self.links.new(value, socket)

    def math(self, op, a, b):
        node = self.nodes.new("ShaderNodeMath")
        node.operation = op
        self.set(node.inputs[0], a)
        self.set(node.inputs[1], b)
        return node.outputs[0]

    def smooth(self, value, low, high):
        node = self.nodes.new("ShaderNodeMapRange")
        node.clamp = True
        node.interpolation_type = "SMOOTHSTEP"
        self.set(node.inputs["Value"], value)
        self.set(node.inputs["From Min"], low)
        self.set(node.inputs["From Max"], high)
        node.inputs["To Min"].default_value = 0.
        node.inputs["To Max"].default_value = 1.
        return node.outputs["Result"]

    def noise(self, sx, sy, sz, salt, detail):
        # Normalize before adding geographic origin to keep float precision.
        # Seed changes a deterministic 3D phase, independent of tile size,
        # render samples, and Python's process-randomized hash.
        divisors = (1./sx, 1./sy, 1./(sz*self.scale))
        rng = random.Random((self.seed << 16) + salt)
        phase = tuple(rng.uniform(-64.,64.) for _ in range(3))
        mul = self.nodes.new("ShaderNodeVectorMath")
        mul.operation = "MULTIPLY"
        self.links.new(self.coord, mul.inputs[0])
        mul.inputs[1].default_value = divisors
        add = self.nodes.new("ShaderNodeVectorMath")
        add.operation = "ADD"
        self.links.new(mul.outputs["Vector"], add.inputs[0])
        add.inputs[1].default_value = (self.origin[0]/sx+phase[0], self.origin[1]/sy+phase[1], phase[2])
        node = self.nodes.new("ShaderNodeTexNoise")
        node.noise_dimensions = "3D"
        node.inputs["Scale"].default_value = 1.
        node.inputs["Detail"].default_value = detail
        node.inputs["Roughness"].default_value = 0.62
        self.links.new(add.outputs["Vector"], node.inputs["Vector"])
        return node.outputs["Fac"]

    def density(self, value, extinction):
        self.links.new(self.math("MULTIPLY", value, extinction/self.scale), self.volume.inputs["Density"])


def _cloud(origin, scale, profile, amount, seed, affine, anisotropy=0.35, reference=0.):
    base, top, xy, zz, detail, bias, extinction = PROFILES[profile]
    # Cloud profile altitudes relative to the source datum zero (not a
    # tile-local terrain minimum). A source reference of -1000 m must not
    # lower all clouds by 1000 m. Mountain summits may intersect clouds.
    base-=reference
    top-=reference
    field = Field("RustMap actual cloud volume · "+profile, origin, scale, seed, (0.95,0.97,1.), anisotropy, affine)
    broad = field.noise(xy, xy/(2.8 if profile == "cirrus" else 1.0), zz, 13, 2.5)
    fine = field.noise(detail, detail/(1.9 if profile == "cirrus" else 1.0), zz*0.25, 29, 2.)
    mix = field.math("ADD", field.math("MULTIPLY", broad, 0.78), field.math("MULTIPLY", fine, 0.22))
    # Coverage, softness and opacity independently respond to amount.
    # A wider weather-system field clusters and separates many local
    # bodies rather than repeating equally dense isolated noise puffs.
    coverage = field.noise(xy*5., xy*5., zz*8., 7, 1.4)
    threshold = field.math("ADD", 0.68-0.24*amount+bias,
                           field.math("MULTIPLY", field.math("SUBTRACT", 0.5, coverage), 0.42))
    shape = field.smooth(mix, threshold, field.math("ADD", threshold, 0.19))
    height = field.math("DIVIDE", field.math("SUBTRACT", field.z, base), top-base)
    lower = field.smooth(height, 0., 0.16)
    ceiling = field.math("ADD", 0.61, field.math("MULTIPLY", broad, 0.39))
    upper = field.smooth(field.math("SUBTRACT", ceiling, height), 0., 0.24)
    envelope = field.math("MULTIPLY", lower, upper)
    field.density(field.math("MULTIPLY", shape, envelope), extinction*amount)
    return field.material, base, top


def _terrain_height_image(source, origin, scale, span, gltf, binary_start):
    """Height texture of the original DEM facets, never rooftops or foliage.

    Source coordinates are relative east/up/south in glTF. The texture's
    lattice is anchored to projected world coordinates. Missing source cells
    are transparent (not fabricated measured elevations). Texture sampling
    is solely for the fog field: it never changes the rendered DEM geometry.
    """
    meshes, materials = gltf.get("meshes", []), gltf.get("materials", [])
    positions = []
    with open(source, "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as data:
        for mesh in meshes:
            for primitive in mesh.get("primitives", []):
                material = materials[primitive["material"]]
                if not material.get("extras", {}).get("rustmapFogGround", False):
                    continue
                if "indices" in primitive or primitive.get("mode", 4) != 4:
                    raise ValueError("Unsupported physical fog terrain topology")
                accessor = gltf["accessors"][primitive["attributes"]["POSITION"]]
                view = gltf["bufferViews"][accessor["bufferView"]]
                if accessor.get("type") != "VEC3" or accessor.get("componentType") != 5126 or accessor["count"] % 3 or view.get("byteStride", 12) != 12:
                    raise ValueError("Invalid physical fog terrain accessor")
                offset = binary_start + view.get("byteOffset", 0) + accessor.get("byteOffset", 0)
                xyz = np.frombuffer(data, dtype="<f4", count=accessor["count"]*3, offset=offset).reshape(-1,3)
                # Copy before closing the memory map; inverse glTF axis only.
                positions.append(np.stack((xyz[:,0], -xyz[:,2], xyz[:,1]/scale), axis=-1))
                del xyz
    if not positions:
        return None, {"grounding":"flat_synthetic_reference_no_dem", "ground_range_m":[0.,0.]}
    xyz = np.concatenate(positions)
    if not np.isfinite(xyz).all():
        raise ValueError("Invalid physical fog terrain coordinates")
    # DEM triangles are a tiny fraction of source geometry. Explicit memory
    # guard denies malformed/unbounded scenes, never silently substitutes flat.
    if len(xyz) > 1800000:
        raise ValueError("Physical fog terrain acceleration capacity exceeded")
    lo, hi = xyz.min(axis=0), xyz.max(axis=0)
    # Quantize step to power of two, world-aligned. Raster resolution remains
    # bounded independently of output pixels and source geometry density.
    requested = max(4.*scale, span/256., float(max(hi[0]-lo[0], hi[1]-lo[1]))/480.)
    step = 2.**math.ceil(math.log2(requested))
    x0 = math.floor((origin[0]+float(lo[0]))/step)*step-origin[0]
    y0 = math.floor((origin[1]+float(lo[1]))/step)*step-origin[1]
    nx = math.ceil((float(hi[0])-x0)/step)+1
    ny = math.ceil((float(hi[1])-y0)/step)+1
    dz = max(1., float(hi[2]-lo[2])); ground_min=float(lo[2])
    verts=xyz.tolist(); faces=[(i,i+1,i+2) for i in range(0,len(verts),3)]
    tree=BVHTree.FromPolygons(verts, faces, all_triangles=True)
    del verts, faces, xyz, positions
    rgb=np.zeros((ny,nx,4),dtype=np.float32);rgb[:,:,3]=1.
    top=float(hi[2])+1.
    for y in range(ny):
        for x in range(nx):
            hit=tree.ray_cast((x0+x*step,y0+y*step,top),(0.,0.,-1.),dz+2.)[0]
            if hit is not None:
                rgb[y,x,0]=(hit.z-ground_min)/dz;rgb[y,x,1]=1.
    img=bpy.data.images.new("RustMap DEM height sampled for fog",width=nx,height=ny,float_buffer=True,alpha=True)
    img.colorspace_settings.name="Non-Color"
    img.pixels.foreach_set(rgb.ravel());img.update()
    return (img,x0,y0,step,nx,ny,ground_min,dz), {"grounding":"source_dem_facets", "ground_range_m":[ground_min,float(hi[2])],"height_texture_size":[nx,ny],"known_samples":int(np.count_nonzero(rgb[:,:,1]))}


def _ground(field, height_texture):
    if height_texture is None:
        return 0., 1.
    img,x0,y0,step,nx,ny,low,dz=height_texture
    # Texel centres coincide with the globally aligned DEM samples.
    add=field.nodes.new("ShaderNodeVectorMath");add.operation="ADD"
    field.links.new(field.coord,add.inputs[0]);add.inputs[1].default_value=(-x0+step/2.,-y0+step/2.,0.)
    mul=field.nodes.new("ShaderNodeVectorMath");mul.operation="MULTIPLY"
    field.links.new(add.outputs["Vector"],mul.inputs[0]);mul.inputs[1].default_value=(1./(nx*step),1./(ny*step),0.)
    tex=field.nodes.new("ShaderNodeTexImage");tex.image=img;tex.interpolation="Linear";tex.extension="CLIP"
    field.links.new(mul.outputs["Vector"],tex.inputs["Vector"])
    sep=field.nodes.new("ShaderNodeSeparateColor");field.links.new(tex.outputs["Color"],sep.inputs["Color"])
    known=field.smooth(sep.outputs["Green"],0.5,0.99)
    height=field.math("DIVIDE",sep.outputs["Red"],field.math("MAXIMUM",sep.outputs["Green"],0.001))
    return field.math("ADD",low,field.math("MULTIPLY",height,dz)),known


def _fog(origin, scale, amount, seed, substantial, affine, terrain, fog_height, fog_visibility, anisotropy):
    texture,report=terrain
    height_m=fog_height
    bottom=report["ground_range_m"][0]-max(6.,height_m*.15)
    top=report["ground_range_m"][1]+height_m
    field=Field("RustMap ground-following fog volume",origin,scale,seed,(0.91,0.94,0.97),anisotropy,affine)
    ground,known=_ground(field,texture)
    # Dense at ground level, smoothly thins upward within height_m metres.
    agl=field.math("SUBTRACT",field.z,ground)
    lower=field.smooth(agl,-max(6.,height_m*.15),-0.5)
    upper=field.math("SUBTRACT",1.,field.smooth(agl,height_m*.08,height_m))
    density=field.math("MULTIPLY",known,field.math("MULTIPLY",lower,upper))
    noise=field.noise(1200.,1800.,height_m*.8,71,2.)
    shape=field.math("ADD",0.66,field.math("MULTIPLY",noise,0.68))
    # Koschmieder extinction estimate: contrast 2% at visibility metres.
    extinction=3.912/fog_visibility*amount*(1. if substantial else .22)
    field.density(field.math("MULTIPLY",density,shape),extinction)
    report.update(height_agl_m=height_m,visibility_m=fog_visibility,extinction_m_inv=extinction)
    return (field.material,bottom,top),report

def add_weather(scene, camera, source, affine, span, sun, tilt, mode, intensity, cloud, seed, min_source_z, fog_height=100, fog_visibility=160, weather_anisotropy=35):
    if mode not in ("clear","cloudy","fog","rain","snow") or cloud not in PROFILES:
        raise ValueError("Invalid Blender weather profile")
    if not 0 <= intensity <= 100 or not 0 <= seed <= 0xffffffff:
        raise ValueError("Invalid Blender weather intensity or seed")
    if mode == "clear" or intensity == 0:
        return {"mode": "clear", "volume_objects": 0}
    if not 5 <= fog_height <= 1000 or not 20 <= fog_visibility <= 5000 or not 0 <= weather_anisotropy <= 85:
        raise ValueError("Invalid Blender fog height or visibility")
    origin, scale, reference, gltf, binary_start = source_reference(source, with_metadata=True)
    amount = intensity/100.
    profile = "cumulonimbus" if cloud == "auto" and mode in ("rain","snow") else cloud
    layers = []
    fog_report = None
    if mode in ("cloudy","rain","snow"):
        layers.append(_cloud(origin, scale, profile, amount, seed, affine, weather_anisotropy/100., reference))
    if mode in ("fog","cloudy","rain","snow"):
        terrain = _terrain_height_image(source, origin, scale, span, gltf, binary_start)
        fog, fog_report = _fog(origin, scale, amount, seed, mode == "fog", affine, terrain, fog_height, fog_visibility, weather_anisotropy/100.)
        layers.append(fog)

    # Visible ray + sun-shadow corridor, not one tiny cloud box per tile.
    # The field has no footprint-relative texture coordinates; padding only
    # bounds evaluation of the same continuous density function.
    top = max(x[2] for x in layers)*scale
    bottom = min(x[1] for x in layers)*scale
    solar_slope = math.hypot(sun[0], sun[1])/max(0.06, abs(sun[2]))
    sweep = max(abs(bottom), abs(top), abs(min_source_z))*(
        math.tan(math.radians(tilt)) + solar_slope + 0.18)
    radius = span/2 + sweep + 256.*scale
    objects = [_box(material.name, radius, low*scale, high*scale, affine, material)
               for material,low,high in layers]
    bpy.context.view_layer.update()
    corners = [o.matrix_world @ Vector(v) for o in objects for v in o.bound_box]
    # Camera remains fixed east/north, Euler and ortho scale untouched.
    # Increase only altitude/clipping so cirrus also lies below the camera.
    camera.location.z = max(camera.location.z, max(v.z for v in corners)+100.*scale)
    camera.data.clip_end = max(camera.data.clip_end,
                               camera.location.z-min(min_source_z,min(v.z for v in corners))+100.*scale)
    if scene.render.engine == "CYCLES":
        scene.cycles.volume_bounces = 2
        scene.cycles.volume_max_steps = 2048
        scene.cycles.volume_step_rate = 0.5
    else:
        scene.eevee.volumetric_samples = 128
        scene.eevee.use_volumetric_shadows = True
        scene.eevee.volumetric_shadow_samples = 32
        scene.eevee.volumetric_end = camera.data.clip_end
    return {"mode": "blender-participating-media-synthetic", "weather": mode,
            "profile": profile, "intensity": intensity, "seed": seed,
            "volume_objects": len(objects), "height_ranges_m": [[low,high] for _,low,high in layers],
            "source_reference_m": reference, "projected_scale": scale, "fog": fog_report, "cloud_altitude_reference":"source_vertical_datum_zero","anisotropy":weather_anisotropy/100.,
            "world_center": list(origin), "shadow_corridor_radius_projected_m": radius}
