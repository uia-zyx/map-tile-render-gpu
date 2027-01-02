"""Physical, reusable woodland models on explicitly classified source triangles.

The global jitter lattice models illustrative stands, never a surveyed tree
inventory. Placement does not depend on camera zoom or image resolution.
"""
import json
import math
from pathlib import Path
import struct
import numpy as np
import bpy
from mathutils import Matrix

CHUNK = 128
BATCH = 262144
RAM_BYTES_PER_INSTANCE = 768  # conservative point + instance + BVH allowance


def metadata(path):
    with open(path, "rb") as file:
        header = file.read(20)
        length = struct.unpack_from("<I", header, 12)[0]
        if header[:4] != b"glTF" or header[16:20] != b"JSON":
            raise ValueError("Invalid projected forest GLB")
        return json.loads(file.read(length)).get("extras", {})


def available_ram():
    """OS and cgroup limits, whichever is smaller."""
    available = []
    try:
        for line in Path("/proc/meminfo").read_text().splitlines():
            if line.startswith("MemAvailable:"):
                available.append(int(line.split()[1]) * 1024)
    except OSError:
        pass
    for limit, used in (("/sys/fs/cgroup/memory.max", "/sys/fs/cgroup/memory.current"),
                        ("/sys/fs/cgroup/memory/memory.limit_in_bytes", "/sys/fs/cgroup/memory/memory.usage_in_bytes")):
        try:
            maximum = Path(limit).read_text().strip()
            if maximum != "max":
                available.append(max(0, int(maximum) - int(Path(used).read_text())))
        except (OSError, ValueError):
            pass
    return min(available, default=2 * 1024**3)


def hash64(x, y, seed):
    # Unsigned wrapping arithmetic is intentional and yields world-fixed samples.
    with np.errstate(over="ignore"):
        h = x.astype(np.uint64) * np.uint64(0x9E3779B97F4A7C15)
        h ^= y.astype(np.uint64) * np.uint64(0xD6E8FEB86659FD93)
        h ^= np.uint64(seed)
        h ^= h >> np.uint64(30)
        h *= np.uint64(0xBF58476D1CE4E5B9)
        h ^= h >> np.uint64(27)
        h *= np.uint64(0x94D049BB133111EB)
        return h ^ (h >> np.uint64(31))


def unit(hash_value):
    return (hash_value >> np.uint64(11)).astype(np.float64) / (1 << 53)


def source_triangles(meshes, blockers=False):
    """Read imported indexed triangles rather than reconstruct source polygons.

    Forest holes and DEM are already clipped/draped in the source exporter.
    Layer overlaps are deduplicated by one lattice index per cell.
    """
    for obj in meshes:
        def selected(mat):
            if not mat:
                return False
            if blockers:
                return (mat.get("rustmapPbrKind") in ("water", "asphalt") or
                        mat.get("rustmapSeasonSurface") in ("roof","broadleaf","evergreen","mixed") or
                        bool(mat.get("rustmapLeafCutout")))
            return bool(mat.get("rustmapSyntheticCanopy"))
        mat_ids = {i for i, mat in enumerate(obj.data.materials) if selected(mat)}
        if not mat_ids:
            continue
        coords = np.empty(len(obj.data.vertices) * 3, np.float32)
        obj.data.vertices.foreach_get("co", coords)
        m = np.asarray(obj.matrix_world, dtype=np.float64)
        coords = coords.reshape((-1, 3)).astype(np.float64) @ m[:3, :3].T + m[:3, 3]
        obj.data.calc_loop_triangles()
        for face in obj.data.loop_triangles:
            if face.material_index in mat_ids:
                tri = coords[list(face.vertices)]
                if not blockers:
                    # Remove cartographic 2cm/layer display separation from
                    # the true ground pivot; this is not physical elevation.
                    tri[:, 2] -= float(obj.data.materials[face.material_index].get("displayElevationBiasMetres",0.))
                yield tri


def blocks_and_area(triangles, origin, step, block_limit):
    blocks = {}
    area = 0.
    for tri in triangles:
        p = tri[:, :2] + origin
        cross = (p[1, 0] - p[0, 0]) * (p[2, 1] - p[0, 1]) - (p[1, 1] - p[0, 1]) * (p[2, 0] - p[0, 0])
        if abs(cross) < 1e-8:
            continue
        area += abs(cross) / 2
        a = np.floor(p.min(axis=0) / (step * CHUNK)).astype(np.int64)
        b = np.floor(p.max(axis=0) / (step * CHUNK)).astype(np.int64)
        for by in range(a[1], b[1] + 1):
            for bx in range(a[0], b[0] + 1):
                blocks.setdefault((bx, by), []).append(tri)
                if len(blocks) > block_limit:
                    raise MemoryError("physical forest memory capacity exceeded: block index")
    return blocks, area


def blocker_index(triangles, blocks, origin, step):
    result = {}
    for tri in triangles:
        p = tri[:, :2]+origin
        a = np.floor(p.min(axis=0)/(step*CHUNK)).astype(np.int64)
        b = np.floor(p.max(axis=0)/(step*CHUNK)).astype(np.int64)
        for by in range(a[1],b[1]+1):
            for bx in range(a[0],b[0]+1):
                key = (bx,by)
                if key in blocks:
                    result.setdefault(key,[]).append(tri)
    return result


def placements(blocks, origin, step, seed, blockers=None):
    """One deterministic jittered point per global cell, exact triangle test.

    Yield batches grouped by block; overlapping faces choose the highest
    draped height, and no cell can be represented twice.
    """
    yy, xx = np.mgrid[:CHUNK, :CHUNK]
    for (bx, by), triangles in sorted(blocks.items()):
        ix = (xx + bx * CHUNK).ravel()
        iy = (yy + by * CHUNK).ravel()
        h = hash64(ix, iy, seed)
        u = unit(h)
        v = unit(hash64(ix, iy, seed + 1))
        x = (ix + 0.18 + u * 0.64) * step - origin[0]
        y = (iy + 0.18 + v * 0.64) * step - origin[1]
        z = np.full(x.shape, -np.inf)
        blocked_count = 0
        # A point can enter classified woodland only. Actual mapped roofs,
        # water, paved roads and tree silhouettes override illustrative roots.
        for tri, blocked in [(t,False) for t in triangles]+[(t,True) for t in (blockers or {}).get((bx,by),[])]:
            x0, y0, z0 = tri[0]
            x1, y1, z1 = tri[1]
            x2, y2, z2 = tri[2]
            # Cheap local-bbox filter before evaluating the barycentric weights.
            mask = (x >= min(x0, x1, x2)) & (x <= max(x0, x1, x2)) & (y >= min(y0, y1, y2)) & (y <= max(y0, y1, y2))
            if blocked:
                mask &= np.isfinite(z)
            if not np.any(mask):
                continue
            idx = np.flatnonzero(mask)
            det = (x1-x0)*(y2-y0)-(y1-y0)*(x2-x0)
            if abs(det) < 1e-8:
                continue
            a = ((x[idx]-x0)*(y2-y0)-(y[idx]-y0)*(x2-x0))/det
            b = ((x1-x0)*(y[idx]-y0)-(y1-y0)*(x[idx]-x0))/det
            inside = (a >= -1e-9) & (b >= -1e-9) & (a+b <= 1+1e-9)
            idx = idx[inside]
            if blocked:
                blocked_count += len(idx)
                z[idx] = -np.inf
            else:
                z[idx] = np.maximum(z[idx], z0 + a[inside]*(z1-z0) + b[inside]*(z2-z0))
        keep = np.isfinite(z)
        if np.any(keep):
            # Tree species, height and yaw have no dependence on triangle order.
            species = (h[keep] % np.uint64(3)).astype(np.int32)
            height = 0.80 + 0.4 * unit(hash64(ix[keep], iy[keep], seed+2))
            yaw = 2*np.pi*unit(hash64(ix[keep], iy[keep], seed+3))
            coords = np.column_stack((x[keep], y[keep], z[keep]))
            yield coords, species, height, yaw, blocked_count
        elif blocked_count:
            yield np.empty((0,3)), np.empty(0,np.int32), np.empty(0), np.empty(0), blocked_count


def srgb_linear(x):
    x = x/255.
    return x/12.92 if x <= .04045 else ((x+.055)/1.055)**2.4


def close_detail(mat, rgb, crown, footprint):
    # A model's generated coordinates are normalized, so these frequencies
    # preserve the same leaf/bark pattern for every physical instance at
    # different Mercator latitudes. Fade microtexture below its pixel size.
    w = min(1.,max(0.,(1.5-footprint)/1.25))
    if w <= 0.:
        return
    tree=mat.node_tree
    n,l=tree.nodes,tree.links
    bsdf=n.get("Principled BSDF")
    coord=n.new("ShaderNodeTexCoord")
    source=coord.outputs["Generated"]
    if not crown:
        grooves=n.new("ShaderNodeVectorMath")
        grooves.operation="MULTIPLY"
        grooves.inputs[1].default_value=(12,12,.8)
        l.new(source,grooves.inputs[0])
        source=grooves.outputs["Vector"]
    noise=n.new("ShaderNodeTexNoise")
    noise.inputs["Scale"].default_value=12 if crown else 5
    noise.inputs["Detail"].default_value=3
    noise.inputs["Roughness"].default_value=.7
    l.new(source,noise.inputs["Vector"])
    ramp=n.new("ShaderNodeValToRGB")
    base=list(map(srgb_linear,rgb))
    for element,pos,factor in zip(ramp.color_ramp.elements,(.20,.80),(1-.48*w,1+.38*w)):
        element.position=pos
        element.color=(*[min(1.,channel*factor) for channel in base],1)
    l.new(noise.outputs["Fac"],ramp.inputs["Fac"])
    l.new(ramp.outputs["Color"],bsdf.inputs["Base Color"])
    micro=n.new("ShaderNodeTexNoise")
    micro.inputs["Scale"].default_value=38 if crown else 9
    micro.inputs["Detail"].default_value=2
    l.new(source,micro.inputs["Vector"])
    bump=n.new("ShaderNodeBump")
    bump.inputs["Strength"].default_value=w*(.26 if crown else .38)
    bump.inputs["Distance"].default_value=.045 if crown else .032
    l.new(micro.outputs["Fac"],bump.inputs["Height"])
    l.new(bump.outputs["Normal"],bsdf.inputs["Normal"])


def model(species, season, footprint=1000.):
    path = Path(__file__).parent / ("forest-"+species+".json")
    # Same pinned CC0 models as the native engine, not new downloaded assets.
    src = json.loads(path.read_text())
    vertices = np.asarray(src["vertices"], np.float64) / 4096.
    mesh = bpy.data.meshes.new("Shared woodland mesh "+species)
    mesh.from_pydata(vertices.tolist(), [], [f[:3] for f in src["faces"]])
    for i, color in enumerate(src["colors"]):
        rgb = tuple(color)
        crown = rgb[1] > rgb[0] and rgb[1] > rgb[2]
        if crown:
            if season == 1:
                rgb = (94, 148, 68) if species != "pine" else (75, 120, 66)
            elif season == 2:
                rgb = {"oak": (174, 112, 52), "broadleaf": (191, 131, 56), "pine": (70, 111, 58)}[species]
            elif season == 3:
                rgb = (135, 146, 132) if species == "pine" else (172, 173, 160)
        mat = bpy.data.materials.new(f"CC0 {species} {'crown' if crown else 'wood'}")
        mat.use_nodes = True
        bsdf = mat.node_tree.nodes.get("Principled BSDF")
        bsdf.inputs["Base Color"].default_value = (*map(srgb_linear, rgb), 1)
        bsdf.inputs["Roughness"].default_value = .86
        close_detail(mat,rgb,crown,footprint)
        mesh.materials.append(mat)
    mesh.polygons.foreach_set("material_index", np.asarray([f[3] for f in src["faces"]], np.int32))
    if footprint < 1.5 and species != "pine":
        # Smooth crown normals only; preserve all source positions, faces
        # and hard bark edges. The actual silhouette is still the CC0 mesh.
        crown_indices={i for i,c in enumerate(src["colors"]) if c[1]>c[0] and c[1]>c[2]}
        mesh.polygons.foreach_set("use_smooth",np.asarray([f[3] in crown_indices for f in src["faces"]],np.bool_))
    mesh.update()
    # Not linked as a real scene object: the only rendered copies must be
    # Geometry Nodes instances. Keep object reachable by node datablock.
    obj = bpy.data.objects.new("Shared woodland prototype "+species, mesh)
    return obj


def instancer_group(prototype):
    group = bpy.data.node_groups.new("Shared woodland instances "+prototype.name, "GeometryNodeTree")
    group.interface.new_socket(name="Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
    group.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    n, l = group.nodes, group.links
    src = n.new("NodeGroupInput")
    dst = n.new("NodeGroupOutput")
    info = n.new("GeometryNodeObjectInfo")
    info.inputs["Object"].default_value = prototype
    info.inputs["As Instance"].default_value = True
    inst = n.new("GeometryNodeInstanceOnPoints")
    size = n.new("GeometryNodeInputNamedAttribute")
    size.data_type = "FLOAT"
    size.inputs["Name"].default_value = "tree_scale"
    yaw = n.new("GeometryNodeInputNamedAttribute")
    yaw.data_type = "FLOAT_VECTOR"
    yaw.inputs["Name"].default_value = "tree_rotation"
    for a, b in ((src.outputs["Geometry"], inst.inputs["Points"]),
                 (info.outputs["Geometry"], inst.inputs["Instance"]),
                 (size.outputs["Attribute"], inst.inputs["Scale"]),
                 (yaw.outputs["Attribute"], inst.inputs["Rotation"]),
                 (inst.outputs["Instances"], dst.inputs["Geometry"])):
        l.new(a,b)
    return group


def batch_object(species, arrays, group, affine_parent, affine):
    data = np.concatenate(arrays, axis=0).astype(np.float32, copy=False)
    mesh = bpy.data.meshes.new("Woodland point batch")
    mesh.vertices.add(len(data))
    mesh.vertices.foreach_set("co", np.ascontiguousarray(data[:, :3]).ravel())
    scale = mesh.attributes.new("tree_scale", "FLOAT", "POINT")
    scale.data.foreach_set("value", np.ascontiguousarray(data[:, 3]))
    rot = mesh.attributes.new("tree_rotation", "FLOAT_VECTOR", "POINT")
    vectors = np.zeros((len(data), 3), np.float32)
    vectors[:, 2] = data[:, 4]
    rot.data.foreach_set("vector", vectors.ravel())
    mesh.update()
    obj = bpy.data.objects.new("Physical woodland points "+species,mesh)
    bpy.context.scene.collection.objects.link(obj)
    geo = obj.modifiers.new("Shared woodland model instances", "NODES")
    geo.node_group = group
    # A matrix_parent_inverse can carry arbitrary affine camera shear while
    # keeping the instances shared (no realization / no per-vertex copies).
    obj.parent = affine_parent
    obj.matrix_parent_inverse = affine
    return obj


def add_physical_forest(meshes, source, affine, footprint=1000.):
    extra = metadata(source)
    mode = extra.get("rustmapPhysicalForest")
    if mode is None:
        return {"mode": "native_geometry_or_strict_dsm"}
    bounds = extra["rustmapProjectedTile"]["bounds"]
    origin = np.asarray([(bounds[0]+bounds[2])/2,(bounds[1]+bounds[3])/2])
    step = float(mode["spacingProjectedMetres"])
    model_height = float(mode["modelHeightGroundMetres"])
    seed = int(mode["seed"])
    season = int(mode["season"])
    if not 2 <= step <= 200 or not 1 <= model_height <= 100 or season not in range(4):
        raise ValueError("Invalid fixed woodland placement settings")
    available = available_ram()
    budget = int(available * .55 / RAM_BYTES_PER_INSTANCE)
    if budget < 1:
        raise MemoryError("physical forest memory capacity exceeded: no available instance memory")
    blocks, area = blocks_and_area(source_triangles(meshes), origin, step,
                                   max(64, int(available*.15 / 256)))
    # Exact count is tracked below; area may overcount overlapping source
    # polygons, so do not decline a potentially feasible scene based on it.
    if not blocks:
        return {"mode":"physical_forest_proxies", "instances":0, "source_area_projected_m2":0, "spacing_projected_m":step}
    blockers = blocker_index(source_triangles(meshes,True),blocks,origin,step)
    names = ("oak", "pine", "broadleaf")
    prototypes = [model(name, season, footprint) for name in names]
    groups = [instancer_group(proto) for proto in prototypes]
    parent = bpy.data.objects.new("Projected woodland affine parent", None)
    bpy.context.scene.collection.objects.link(parent)
    chunks = [[],[],[]]
    counts = [0,0,0]
    pending = [0,0,0]
    objects = []
    blocked_count = 0
    for coords, species, height, yaw, blocked in placements(blocks, origin, step, seed, blockers):
        blocked_count += blocked
        if sum(counts) + len(coords) > budget:
            raise MemoryError(f"physical forest memory capacity exceeded: at least {sum(counts)+len(coords)} placements, admitted {budget}; no trees trimmed")
        # Ground metres -> EPSG:3857 metres; latitude varies across the scene.
        scale = height * model_height * np.cosh((coords[:,1]+origin[1])/6378137.)
        data = np.column_stack((coords,scale,yaw)).astype(np.float32)
        for i in range(3):
            part = data[species == i]
            if len(part):
                counts[i] += len(part)
                pending[i] += len(part)
                chunks[i].append(part)
                if pending[i]>=BATCH:
                    objects.append(batch_object(names[i],chunks[i],groups[i],parent,affine))
                    chunks[i].clear()
                    pending[i]=0
    for i in range(3):
        if pending[i]:
            objects.append(batch_object(names[i],chunks[i],groups[i],parent,affine))
    bpy.context.view_layer.update()
    # Ensure affine parent inverse remains exact after dependency evaluation.
    for obj in objects:
        if np.max(np.abs(np.asarray(obj.matrix_world)-np.asarray(affine))) > 1e-5:
            raise RuntimeError("woodland affine instance registration failed")
    report = {"mode":"physical_forest_proxies","instances":sum(counts),
              "source_conflict_roots_excluded":blocked_count,"species_counts":dict(zip(names,counts)),"point_batches":len(objects),
              "shared_meshes":len(prototypes),"shared_model_faces":sum(len(p.data.polygons) for p in prototypes),
              "unshared_equivalent_faces":sum(n*len(p.data.polygons) for n,p in zip(counts,prototypes)),
              "close_prototype_texture":footprint<1.5,"spacing_projected_m":step,"model_height_ground_m":model_height,"source_area_projected_m2":area,
              "admitted_instances":budget,"season":season,"provenance":"Kenney Nature Kit 2.1 CC0 illustrative instances, not tree inventory"}
    print("Physical forest instance accounting: "+json.dumps(report),flush=True)
    return report
