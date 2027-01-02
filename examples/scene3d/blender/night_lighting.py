"""Physical Blender lights from source-tagged facade/fixture geometry.

Existing facade windows and mapped lamp apertures are illustrative emitters;
inferred entrance apertures are explicitly tied to mapped building walls.
Neither model nor powered state is an observed night image.
"""
import math
from collections import defaultdict
import bpy
from mathutils import Vector

EMISSION = {
    # Linear RGB and emission radiance multipliers. Emitter sizes remain
    # their original physical, source-projected footprint at every zoom.
    "window_warm": ((1., 0.56, 0.17), 5.5),
    "window_amber": ((1., 0.35, 0.07), 4.),
    "window_neutral": ((0.75, 0.85, 1.), 4.5),
    "street_lamp": ((1., 0.66, 0.25), 16.),
    "entrance_lamp": ((1., 0.61, 0.19), 125.),
    "vehicle_headlight": ((1., 0.94, 0.76), 120.),
    "vehicle_taillight": ((1., 0.025, 0.01), 25.),
}


def _emit(material, semantic, scale, strength):
    if not material.use_nodes:
        raise ValueError("Missing node material on a tagged night emitter")
    tree = material.node_tree
    bsdfs = [node for node in tree.nodes if node.type == "BSDF_PRINCIPLED"]
    if len(bsdfs) != 1:
        raise ValueError("Expected one native emitter principled material")
    bsdf = bsdfs[0]
    color, energy = EMISSION[semantic]
    bsdf.inputs["Emission Color"].default_value = (*color, 1.)
    # Radiance of area lighting remains independent of scene scale.
    # A building-attached lamp is brighter on its physical downward side
    # and has a weak upward diffuser, not a point enlarged to screen pixels.
    amount = energy*strength
    if semantic == "entrance_lamp":
        back = tree.nodes.new("ShaderNodeNewGeometry").outputs["Backfacing"]
        gain = tree.nodes.new("ShaderNodeMath");gain.operation = "MULTIPLY_ADD"
        tree.links.new(back,gain.inputs[0]);gain.inputs[1].default_value = -0.92*amount
        gain.inputs[2].default_value = amount
        tree.links.new(gain.outputs[0],bsdf.inputs["Emission Strength"])
    else:
        bsdf.inputs["Emission Strength"].default_value = amount
    # Explicit spots illuminate streets from actual apertures. Don't sample
    # those tiny visible meshes as a second independent direct emitter.
    material.cycles.emission_sampling = "NONE" if semantic in ("street_lamp","vehicle_headlight") else "FRONT_BACK"


def _apertures(meshes, semantic="street_lamp", normals=False):
    """Connected component centres of the pinned mapped lamp apertures.
    GLB triangle vertices are duplicated; join coincident vertex positions,
    not object/material IDs (one GLB primitive can contain thousands).
    """
    vertices = {}
    coords = []
    parents = []
    face_normals = []
    def index(v):
        key = tuple(round(float(c)*10000) for c in v)
        if key not in vertices:
            vertices[key] = len(parents)
            parents.append(len(parents))
            coords.append(Vector(tuple(c/10000 for c in key)))
        return vertices[key]
    def root(i):
        while parents[i] != i:
            parents[i] = parents[parents[i]]
            i = parents[i]
        return i
    for obj in meshes:
        slots={i for i,m in enumerate(obj.data.materials) if m is not None and m.get("rustmapNightEmission") == semantic}
        if not slots:
            continue
        for p in obj.data.polygons:
            if p.material_index not in slots:
                continue
            points=[obj.matrix_world @ obj.data.vertices[v].co for v in p.vertices]
            ids=[index(v) for v in points]
            if normals:
                face_normals.append((ids[0],(points[1]-points[0]).cross(points[2]-points[0])))
            for i in ids[1:]:
                a,b=root(ids[0]),root(i)
                if a!=b: parents[max(a,b)] = min(a,b)
    comp = defaultdict(list)
    for i, v in enumerate(coords):
        comp[root(i)].append(v)
    if not normals:
        return sorted((sum(vs,Vector((0.,0.,0.)))/len(vs) for vs in comp.values()),key=lambda p:tuple(p))
    accum = defaultdict(lambda:Vector((0.,0.,0.)))
    for index_, normal in face_normals:
        accum[root(index_)] += normal
    return sorted(((sum(vs,Vector((0.,0.,0.)))/len(vs),accum[k].normalized()) for k,vs in comp.items()),
                  key=lambda p:tuple(p[0]))


def apply(meshes, source, affine, enabled, strength):
    if not math.isfinite(strength) or not 0 <= strength <= 2:
        raise ValueError("Invalid artificial light strength")
    report={"mode":"off","window_faces":0,"entrance_faces":0,"street_lamps":0,"street_aperture_faces":0,"vehicle_headlight_faces":0,"vehicle_taillight_faces":0,"vehicle_headlights":0}
    if not enabled or strength==0:
        return report
    # The source geographic reference is the same as the weather volume.
    from weather_volume import source_reference
    _, scale, _ = source_reference(source)
    materials = {}
    for obj in meshes:
        slots = {i:m for i,m in enumerate(obj.data.materials) if m is not None and m.get("rustmapNightEmission") in EMISSION}
        if not slots:
            continue
        for p in obj.data.polygons:
            material=slots.get(p.material_index)
            if material is None:
                continue
            kind=material["rustmapNightEmission"]
            bucket=("window_faces" if kind.startswith("window_") else "entrance_faces" if kind=="entrance_lamp"
                    else "vehicle_headlight_faces" if kind=="vehicle_headlight"
                    else "vehicle_taillight_faces" if kind=="vehicle_taillight" else "street_aperture_faces")
            report[bucket]+=1
            materials[material.name]=(material,kind)
    for material,kind in materials.values():
        _emit(material,kind,scale,strength)
    # Actual directional street spots; physical atmospheric scattering and
    # surface illumination are both calculated by Blender. The transform
    # keeps source direction consistent with the tilted cartographic affine.
    down=(affine.to_3x3()@Vector((0.,0.,-1.))).normalized()
    for i, center in enumerate(_apertures(meshes)):
        lamp=bpy.data.lights.new("Mapped aperture light",type="SPOT")
        lamp.energy=95.*scale*scale*strength
        lamp.color=(1.,0.68,0.30)
        lamp.shadow_soft_size=0.16*scale
        lamp.spot_size=math.radians(130)
        lamp.spot_blend=0.72
        obj=bpy.data.objects.new("Mapped street light",lamp)
        bpy.context.scene.collection.objects.link(obj)
        obj.location=center+down*(0.045*scale)
        obj.rotation_euler=down.to_track_quat("-Z","Y").to_euler()
        report["street_lamps"]+=1
    # Real narrow beams, only from already-rendered illustrative car
    # apertures. Recover horizontal source normal after affine deformation.
    # No extra vehicle samples or screen-sized glowing marks.
    linear=affine.to_3x3()
    for center, normal in _apertures(meshes,"vehicle_headlight",normals=True):
        forward=linear.transposed()@normal
        forward.z=0.
        if forward.length<1e-5:
            continue
        forward.normalize()
        direction=(linear@Vector((forward.x,forward.y,-0.10))).normalized()
        lamp=bpy.data.lights.new("Illustrative vehicle headlight",type="SPOT")
        lamp.energy=22.*scale*scale*strength
        lamp.color=(1.,0.94,0.78)
        lamp.shadow_soft_size=0.07*scale
        lamp.spot_size=math.radians(42)
        lamp.spot_blend=0.65
        obj=bpy.data.objects.new("Vehicle headlight beam",lamp)
        bpy.context.scene.collection.objects.link(obj)
        obj.location=center+(linear@forward).normalized()*(0.05*scale)
        obj.rotation_euler=direction.to_track_quat("-Z","Y").to_euler()
        report["vehicle_headlights"]+=1
    report["mode"]="source-apertures-and-illustrative-building-entrances"
    return report
