"""Offline material enhancement for explicitly tagged projected RustMap water.

No water elevation, measured bathymetry, turbidity or water-body identity is
invented. Nadir shore tint is distance to the source polygon coverage edge,
not depth. Exterior source coverage is unknown and cannot create shoreline.
"""
import json
import math
import struct
from pathlib import Path

import bpy
import numpy as np
from mathutils import Matrix

# A ground-metre optical shelf is only an illustrative colour cue. The
# coarse mask keeps its entire influence radius at close zoom without
# allocating a giant native-resolution halo.
SHELF_GROUND_METRES = 520.0
MAX_RADIUS = 112
MAX_TRIANGLES = 150_000
MAX_RASTER_WORK = 20_000_000


def projected_bounds(path):
    with Path(path).open("rb") as stream:
        magic, version, total, length, kind = struct.unpack("<4sIIII", stream.read(20))
        if magic != b"glTF" or version != 2 or kind != 0x4E4F534A or not 0 < length <= min(total-20, 32*1024*1024):
            return None
        raw = json.loads(stream.read(length))
    meta = raw.get("extras", {}).get("rustmapProjectedTile", {})
    bounds, source = meta.get("bounds"), meta.get("sourceBounds")
    if meta.get("crs") != "EPSG:3857" or not all(isinstance(a, list) and len(a) == 4 and all(isinstance(v, (int, float)) and math.isfinite(v) for v in a) and a[0] < a[2] and a[1] < a[3] for a in (bounds, source)):
        return None
    return bounds, source, bool(raw.get("extras", {}).get("imagery"))


def is_water(material):
    return material is not None and material.get("rustmapPbrKind") == "water" and not material.get("rustmapMeasuredImagery", False)


def shore_mask(meshes, bounds, source_bounds, span, image_size, shelf_ground_m=SHELF_GROUND_METRES):
    """Bounded projected nadir polygon union raster, never output geometry.

    The mask has a metric shelf and conservative halo, at most 112 samples
    from the mapped boundary. Unknown source coverage is not a land seed.
    """
    core_limit = min(int(image_size), 1024)
    if core_limit < 16:
        return None, "small_image"
    cy=(bounds[1]+bounds[3])/2
    shelf = shelf_ground_m * math.cosh(cy/6378137.0)
    px = max(span / core_limit, shelf / MAX_RADIUS)
    core = int(math.ceil(span / px))
    radius = shelf / px
    halo = int(math.ceil(radius))+2
    n = core + 2 * halo
    origin = -core * px / 2 - halo * px
    mask = np.zeros((n, n), dtype=np.bool_)
    work = total = 0

    for obj in meshes:
        mesh = obj.data
        water_slots = {i for i, mat in enumerate(mesh.materials) if is_water(mat)}
        if not water_slots:
            continue
        mesh.calc_loop_triangles()
        triangles = mesh.loop_triangles
        indices = np.empty(len(triangles), dtype=np.int32)
        triangles.foreach_get("material_index", indices)
        useful = np.isin(indices, list(water_slots))
        total += int(np.count_nonzero(useful))
        if total > MAX_TRIANGLES:
            return None, "source_triangle_budget"
        if not useful.any():
            continue
        vertices = np.empty(len(mesh.vertices) * 3, dtype=np.float32)
        mesh.vertices.foreach_get("co", vertices)
        positions = vertices.reshape(-1, 3).astype(np.float64)
        mat = np.array(obj.matrix_world, dtype=np.float64)
        positions = (positions @ mat[:3, :3].T + mat[:3, 3])[:, :2]
        positions = (positions - origin) / px
        faces = np.empty(len(triangles) * 3, dtype=np.int32)
        triangles.foreach_get("vertices", faces)
        for tri in positions[faces.reshape(-1, 3)[useful]]:
            lo = np.maximum(0, np.ceil(tri.min(axis=0) - 0.5).astype(np.int32))
            hi = np.minimum(n-1, np.floor(tri.max(axis=0) - 0.5).astype(np.int32))
            if np.any(hi < lo):
                continue
            x0, y0 = int(lo[0]), int(lo[1])
            x1, y1 = int(hi[0]), int(hi[1])
            work += (x1-x0+1)*(y1-y0+1)
            if work > MAX_RASTER_WORK:
                return None, "source_raster_budget"
            x, y = np.arange(x0, x1+1)[None, :] + 0.5, np.arange(y0, y1+1)[:, None] + 0.5
            a, b, c = tri
            edge = lambda p, q: (q[0]-p[0])*(y-p[1])-(q[1]-p[1])*(x-p[0])
            area = (b[0]-a[0])*(c[1]-a[1])-(b[1]-a[1])*(c[0]-a[0])
            if abs(area) < 1e-12:
                continue
            sign = 1. if area > 0 else -1.
            inside = (sign*edge(a,b)>=-1e-8) & (sign*edge(b,c)>=-1e-8) & (sign*edge(c,a)>=-1e-8)
            mask[y0:y1+1,x0:x1+1] |= inside

    if not mask.any():
        return None, "no_water_coverage"
    # Projected Blender local XY = east/north relative to source view centre.
    cx, cy = (bounds[0]+bounds[2])/2, (bounds[1]+bounds[3])/2
    coords = origin + (np.arange(n)+0.5)*px
    wx, wy = coords[None, :] + cx, coords[:, None] + cy
    known = (wx>=source_bounds[0]) & (wx<=source_bounds[2]) & (wy>=source_bounds[1]) & (wy<=source_bounds[3])
    land = ~mask & known
    seed = np.zeros_like(mask)
    seed[1:,:] |= land[:-1,:]
    seed[:-1,:] |= land[1:,:]
    seed[:,1:] |= land[:,:-1]
    seed[:,:-1] |= land[:,1:]
    seed &= mask & known
    if not seed.any():
        return None, "all_water_or_unknown_shore"
    distance = chamfer_distance(seed)
    # Smooth illumination/absorption proxy. The broad shelf fades before
    # the halo ends, so independently rendered neighbours agree. This
    # represents distance offshore, not bathymetric metres.
    x = np.clip(distance / max(radius,1e-6),0,1)
    # Store normalized distance; each water layer can apply its own width
    # and tint strength. Unknown/land texels are deep, not false shallow.
    x=np.where(mask & known,x,1.)
    pix = np.ones((n,n,4),dtype=np.float32)
    pix[:,:,:3] = x[:,:,None]
    image=bpy.data.images.new("RustMap synthetic source shoreline proximity",width=n,height=n,alpha=False,float_buffer=True)
    image.colorspace_settings.name="Non-Color"
    image.pixels.foreach_set(pix.ravel())
    image.update()
    return (image, origin, n*px, shelf_ground_m), "source_boundary_proximity_not_depth"


def chamfer_distance(seed):
    """Eight-neighbour distance; no periodic wrap, O(rows*cols) storage/work."""
    dist=np.where(seed,0.5,1.0e6).astype(np.float32)
    width=dist.shape[1]
    x=np.arange(width,dtype=np.float32)
    d=np.float32(math.sqrt(2))
    def horizontal(row):
        row[:]=np.minimum.accumulate(row-x)+x
        row[:]=np.minimum.accumulate(row[::-1]-x)[::-1]+x[::-1]
    for reverse in (False,True):
        indices=range(dist.shape[0]-1,-1,-1) if reverse else range(dist.shape[0])
        last=None
        for y in indices:
            row=dist[y]
            if last is not None:
                np.minimum(row,last+1,out=row)
                np.minimum(row[1:],last[:-1]+d,out=row[1:])
                np.minimum(row[:-1],last[1:]+d,out=row[:-1])
            horizontal(row)
            last=row
    return dist


def shader_math(nodes, links, op, left, right=None, label=""):
    node=nodes.new("ShaderNodeMath");node.operation=op;node.label=label
    for i, value in enumerate((left,right)):
        if value is None:
            continue
        if isinstance(value,(int,float)):
            node.inputs[i].default_value=float(value)
        else:
            links.new(value,node.inputs[i])
    return node.outputs[0]


def vec_math(nodes, links, op, value, constant):
    node=nodes.new("ShaderNodeVectorMath");node.operation=op
    links.new(value,node.inputs[0])
    if op=="SCALE":
        node.inputs[3].default_value=constant
    else:
        node.inputs[1].default_value=constant
    return node.outputs["Value" if op=="DOT_PRODUCT" else "Vector"]


def link_old_or_value(links, old, destination, default):
    if old is not None:
        links.new(old,destination)
    else:
        destination.default_value=default


def enhances(material, center, span, size, tilt, azimuth, shore):
    tree=material.node_tree
    if tree is None:
        return False
    nodes,links=tree.nodes,tree.links
    bsdf=next((node for node in nodes if node.type=="BSDF_PRINCIPLED"),None)
    if bsdf is None:
        return False
    normal_strength=max(0.,min(4.,float(material.get("rustmapPbrNormalStrength",0.0))))
    geo=nodes.new("ShaderNodeNewGeometry")
    local=geo.outputs["Position"]
    # Undo the fixed affine camera deformation in shader coordinates so
    # procedural texture wavelengths remain stable for the source position.
    if tilt:
        t,az=math.radians(tilt),math.radians(azimuth)
        e,n=math.sin(az),math.cos(az)
        inverse=Matrix(((1,0,-e*math.tan(t)),(0,1,-n*math.tan(t)),(e*math.sin(t),n*math.sin(t),math.cos(t)))).inverted()
        xyz=nodes.new("ShaderNodeCombineXYZ")
        for i,row in enumerate(inverse):
            links.new(vec_math(nodes,links,"DOT_PRODUCT",local,tuple(row)),xyz.inputs[i])
        local=xyz.outputs[0]

    footprint=span/size
    def noise(period_projected_m, detail, offset):
        # Continuous aperiodic fBm, not a directional sine wave. Normalize
        # local coordinates before translating the stable global origin.
        period=period_projected_m
        vec=vec_math(nodes,links,"SCALE",local,1./period)
        coord=vec_math(nodes,links,"ADD",vec,(center[0]/period+offset,center[1]/period+offset*0.317,offset*0.053))
        tex=nodes.new("ShaderNodeTexNoise")
        tex.noise_dimensions="3D"
        tex.inputs["Scale"].default_value=1.
        tex.inputs["Detail"].default_value=detail
        tex.inputs["Roughness"].default_value=.57
        links.new(coord,tex.inputs["Vector"])
        return tex.outputs["Fac"]
    def centered_weight(period_projected_m,amount,detail,offset):
        atten=1.-max(0.,min(1.,(footprint/period_projected_m-0.16)/0.28))
        return shader_math(nodes,links,"MULTIPLY",shader_math(nodes,links,"SUBTRACT",noise(period_projected_m,detail,offset),0.5),amount*atten)
    # Only subdued, non-repeating large optical variation changes albedo.
    # Detail waves affect normals, never create bright/dark stripes in colour.
    broad=shader_math(nodes,links,"ADD",centered_weight(1150.,.07,2.1,13.),centered_weight(330.,.035,1.5,47.))
    factor=shader_math(nodes,links,"ADD",broad,0.79)
    ripple=shader_math(nodes,links,"ADD",centered_weight(17.,.75,2.,23.),centered_weight(46.,.25,2.,81.))
    base=bsdf.inputs["Base Color"];old=base.links[0].from_socket if base.is_linked else None
    multiply=nodes.new("ShaderNodeMixRGB");multiply.blend_type="MULTIPLY";multiply.label="Synthetic offshore optical variation"
    multiply.inputs[0].default_value=1.
    link_old_or_value(links,old,multiply.inputs[1],tuple(base.default_value))
    links.new(factor,multiply.inputs[2])
    color=multiply.outputs[0]
    own_width=max(0.,min(2000.,float(material.get("rustmapWaterShelfMetres",SHELF_GROUND_METRES))))
    mix_strength=max(0.,min(1.,float(material.get("rustmapWaterShallowMix",1.))))
    if shore is not None and own_width>0. and mix_strength>0.:
        image,origin,scale,max_width=shore
        tex=nodes.new("ShaderNodeTexImage");tex.image=image;tex.interpolation="Linear";tex.extension="CLIP";tex.label="Source shoreline proximity (not depth)"
        coord=vec_math(nodes,links,"ADD",geo.outputs["Position"],(-origin,-origin,0.))
        links.new(vec_math(nodes,links,"SCALE",coord,1./scale),tex.inputs["Vector"])
        # Transform shared normalized distance to this material's width.
        # Smoothstep falls from 1 at the mapped shore to 0 at the chosen width.
        normalized=shader_math(nodes,links,"MULTIPLY",tex.outputs["Color"],max_width/own_width)
        falloff=nodes.new("ShaderNodeMapRange");falloff.clamp=True;falloff.interpolation_type="SMOOTHSTEP"
        falloff.inputs["From Min"].default_value=0.;falloff.inputs["From Max"].default_value=1.
        falloff.inputs["To Min"].default_value=1.;falloff.inputs["To Max"].default_value=0.
        links.new(normalized,falloff.inputs["Value"])
        shore_alpha=shader_math(nodes,links,"MULTIPLY",falloff.outputs["Result"],mix_strength)
        blend=nodes.new("ShaderNodeMixRGB");blend.blend_type="MIX";blend.label="Illustrative littoral optical tint"
        # Deep blue/turquoise transitions are broad and monotonic; the
        # brighter sandy/green shallows occupy just the inner shelf.
        links.new(shader_math(nodes,links,"MULTIPLY",shore_alpha,0.47),blend.inputs[0])
        links.new(color,blend.inputs[1]);blend.inputs[2].default_value=(0.058,0.207,0.158,1.)
        shoal=nodes.new("ShaderNodeMixRGB");shoal.label="Illustrative shallow-water optical absorption"
        shoal.blend_type="MIX"
        shallow=shader_math(nodes,links,"POWER",shore_alpha,7.)
        links.new(shader_math(nodes,links,"MULTIPLY",shallow,0.23),shoal.inputs[0])
        links.new(blend.outputs[0],shoal.inputs[1]);shoal.inputs[2].default_value=(0.18,0.28,0.18,1.)
        color=shoal.outputs[0]
    links.new(color,base)
    if normal_strength>0.:
        bump=nodes.new("ShaderNodeBump");bump.label="Footprint-filtered synthetic water ripples"
        bump.inputs["Strength"].default_value=min(1.,normal_strength)*0.45
        bump.inputs["Distance"].default_value=0.055*max(1.,normal_strength)
        links.new(ripple,bump.inputs["Height"])
        existing=bsdf.inputs["Normal"]
        if existing.is_linked:
            links.new(existing.links[0].from_socket,bump.inputs["Normal"])
        links.new(bump.outputs["Normal"],existing)
    # Preserve authored roughness, metallic and emission; opaque optical
    # surface is intentional, without measurement of bottom or water depth.
    if "IOR" in bsdf.inputs:
        bsdf.inputs["IOR"].default_value=1.333
    material["rustmapWaterDepth"]="not_measured; shoreline-distance optical shelf, opaque surface"
    return True


def enhance_projected_water(source_path, xyz_span, image_size, xyz_tilt=0, xyz_azimuth=135):
    if xyz_span is None:
        return {"water_materials":0,"shore_mode":"non_projected"}
    meta=projected_bounds(source_path)
    if meta is None:
        return {"water_materials":0,"shore_mode":"missing_projected_metadata"}
    bounds,source_bounds,has_imagery=meta
    if has_imagery:
        return {"water_materials":0,"shore_mode":"georeferenced_imagery_preserved","measured_bathymetry":False,"optical_shelf_width_ground_m":SHELF_GROUND_METRES,"surface_spectrum":"aperiodic_micro_normals"}
    pool=[mat for mat in bpy.data.materials if is_water(mat)]
    if not pool:
        return {"water_materials":0,"shore_mode":"no_explicit_water"}
    shelf_width=max((max(0.,min(2000.,float(mat.get("rustmapWaterShelfMetres",SHELF_GROUND_METRES)))) for mat in pool if float(mat.get("rustmapWaterShallowMix",1.))>0.),default=0.)
    shore,mode=((None,"nadir_only") if xyz_tilt else
                ((None,"optical_shelf_disabled") if shelf_width<=0 else
                 shore_mask([obj for obj in bpy.context.scene.objects if obj.type=="MESH"],bounds,source_bounds,xyz_span,image_size,shelf_width)))
    # Call after any camera affine transform; mask is only built for nadir.
    center=((bounds[0]+bounds[2])/2,(bounds[1]+bounds[3])/2)
    enhanced=sum(enhances(mat,center,xyz_span,image_size,xyz_tilt,xyz_azimuth,shore) for mat in pool)
    return {"water_materials":enhanced,"shore_mode":mode,"measured_bathymetry":False,"optical_shelf_width_ground_m":shelf_width,"surface_spectrum":"aperiodic_micro_normals"}
