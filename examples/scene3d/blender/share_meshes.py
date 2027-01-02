"""Opt-in exact sharing of already explicit, byte-identical static GLB meshes."""
import argparse
import copy
import hashlib
import json
from pathlib import Path
import struct

from render import inspect_glb

COMPONENT_BYTES = {5120: 1, 5121: 1, 5122: 2, 5123: 2, 5125: 4, 5126: 4}
TYPE_COMPONENTS = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}
TOP_LEVEL = {"asset", "scene", "scenes", "nodes", "meshes", "materials", "buffers", "bufferViews", "accessors", "images", "textures", "samplers", "cameras", "extras"}


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=True, allow_nan=False).encode("ascii")


def padded(value, pad=b"\0"):
    return value + pad * (-len(value) % 4)


def pack_glb(doc, binary):
    meta = padded(canonical(doc), b" ")
    binary = padded(binary)
    return (struct.pack("<4sII", b"glTF", 2, 28 + len(meta) + len(binary)) +
            struct.pack("<I4s", len(meta), b"JSON") + meta + struct.pack("<I4s", len(binary), b"BIN\0") + binary)


def load_glb(path):
    inspect_glb(path)  # Reject URI resources, including custom extension URIs.
    raw = path.read_bytes()
    json_size = struct.unpack_from("<I", raw, 12)[0]
    doc = json.loads(raw[20:20+json_size])
    offset = 20 + json_size
    if len(raw) < offset + 8:
        raise ValueError("Missing binary GLB chunk")
    length, kind = struct.unpack_from("<I4s", raw, offset)
    if kind != b"BIN\0" or offset + 8 + length != len(raw):
        raise ValueError("Expected one self-contained binary GLB chunk")
    buffers = doc.get("buffers", [])
    if len(buffers) != 1 or type(buffers[0].get("byteLength")) is not int or not 0 <= length - buffers[0]["byteLength"] <= 3:
        raise ValueError("Expected one valid embedded buffer")
    return raw, doc, raw[offset+8:offset+8+buffers[0]["byteLength"]]


def checked_index(index, values, label):
    if type(index) is not int or not 0 <= index < len(values):
        raise ValueError(f"Invalid {label} index")
    return values[index]


def view_data(doc, binary, index):
    view = checked_index(index, doc.get("bufferViews", []), "buffer view")
    start, length = view.get("byteOffset", 0), view.get("byteLength")
    if view.get("buffer") != 0 or type(start) is not int or type(length) is not int or start < 0 or length <= 0 or start + length > len(binary):
        raise ValueError("Invalid embedded buffer view")
    return view, memoryview(binary)[start:start+length]


def accessor_signature(doc, binary, index):
    accessor = checked_index(index, doc.get("accessors", []), "accessor")
    if "sparse" in accessor or "bufferView" not in accessor:
        raise ValueError("Sparse or implicit accessors are not supported")
    size = COMPONENT_BYTES.get(accessor.get("componentType"), 0) * TYPE_COMPONENTS.get(accessor.get("type"), 0)
    count, offset = accessor.get("count"), accessor.get("byteOffset", 0)
    view, data = view_data(doc, binary, accessor["bufferView"])
    if not size or type(count) is not int or count < 1 or type(offset) is not int or offset < 0 or offset + count * size > len(data):
        raise ValueError("Invalid or unsupported accessor")
    if view.get("byteStride", size) != size:
        raise ValueError("Interleaved accessors are intentionally not supported")
    # Compare exact bytes, not a geometric approximation, and retain every
    # accessor property except its address. Python tuple/bytes equality also
    # verifies contents if hashes collide. Explicit view metadata must match.
    meta = {k: v for k, v in accessor.items() if k not in ("bufferView", "byteOffset")}
    view_meta = {k: v for k, v in view.items() if k not in ("byteOffset", "byteLength")}
    return canonical(meta), canonical(view_meta), data[offset:offset+count*size]


def validated_static(doc):
    if set(doc) - TOP_LEVEL:
        raise ValueError("Unsupported GLB features: only static, extension-free meshes may be shared")
    # Extensions or numeric application extras may contain opaque index
    # references; do not rewrite any index table if their semantics are unknown.
    def walk(v, in_extras=False):
        if isinstance(v, dict):
            if not in_extras and "extensions" in v:
                raise ValueError("GLB extensions are not supported by exact sharing")
            for k, value in v.items():
                walk(value, in_extras or k == "extras")
        elif isinstance(v, list):
            for value in v:
                walk(value, in_extras)
        elif in_extras and type(v) in (int, float):
            raise ValueError("Numeric application extras may contain custom index references; refusing rewrite")
    walk(doc)
    for accessor in doc.get("accessors", []):
        if set(accessor) - {"bufferView", "byteOffset", "componentType", "normalized", "count", "type", "max", "min", "name", "extras"}:
            raise ValueError("Unsupported accessor features")
    for view in doc.get("bufferViews", []):
        if set(view) - {"buffer", "byteOffset", "byteLength", "byteStride", "target", "name", "extras"}:
            raise ValueError("Unsupported buffer view features")
    for buffer in doc.get("buffers", []):
        if set(buffer) - {"byteLength", "name", "extras"}:
            raise ValueError("Unsupported buffer features")
    for image in doc.get("images", []):
        if "bufferView" not in image or set(image) - {"bufferView", "mimeType", "name", "extras"}:
            raise ValueError("Unsupported image features")
    for node in doc.get("nodes", []):
        if set(node) - {"name", "children", "mesh", "camera", "matrix", "translation", "rotation", "scale", "extras"}:
            raise ValueError("Unsupported node features")
    for mesh in doc["meshes"]:
        if set(mesh) - {"name", "primitives", "extras"}:
            raise ValueError("Unsupported mesh features")
        for primitive in mesh.get("primitives", []):
            if set(primitive) - {"attributes", "indices", "material", "mode", "extras"} or primitive.get("mode", 4) != 4:
                raise ValueError("Only static triangle primitives may be shared")
            if "POSITION" not in primitive.get("attributes", {}):
                raise ValueError("Triangle primitive has no POSITION")
            if "material" in primitive:
                checked_index(primitive["material"], doc.get("materials", []), "material")


def mesh_signature(doc, binary, mesh, cache):
    def signature(index):
        if index not in cache:
            cache[index] = accessor_signature(doc, binary, index)
        return cache[index]
    parts = []
    for primitive in mesh["primitives"]:
        props = {k: v for k, v in primitive.items() if k not in ("attributes", "indices")}
        attrs = tuple((name, signature(index)) for name, index in sorted(primitive["attributes"].items()))
        indices = signature(primitive["indices"]) if "indices" in primitive else None
        parts.append((canonical(props), attrs, indices))
    return canonical({k: v for k, v in mesh.items() if k != "primitives"}), tuple(parts)


def mesh_counts(doc):
    meshes, accessors = doc["meshes"], doc.get("accessors", [])
    counts = []
    for mesh in meshes:
        total = 0
        for primitive in mesh["primitives"]:
            index = primitive.get("indices", primitive["attributes"]["POSITION"])
            count = checked_index(index, accessors, "accessor").get("count")
            if type(count) is not int or count < 1 or count % 3 or primitive.get("mode", 4) != 4:
                raise ValueError("Invalid triangle count")
            total += count // 3
        counts.append(total)
    refs = [node["mesh"] for node in doc.get("nodes", []) if "mesh" in node]
    return {"mesh_definitions": len(meshes), "nodes_with_mesh": len(refs),
            "referenced_unique_meshes": len(set(refs)),
            "referenced_unique_triangles": sum(checked_index(i, counts, "mesh") for i in set(refs)),
            "triangle_instances": sum(checked_index(i, counts, "mesh") for i in refs)}


def optimize(raw, doc, binary):
    before = mesh_counts(doc)
    if len(doc["meshes"]) < 2:
        reason = "single mesh definition; nodes already share it" if before["nodes_with_mesh"] > 1 else "single mesh definition; no explicit duplicate meshes"
        return raw, {"status": "unchanged", "reason": reason, "before": before, "after": before}
    validated_static(doc)
    cache, seen, remap, kept = {}, {}, {}, []
    for index, mesh in enumerate(doc["meshes"]):
        key = mesh_signature(doc, binary, mesh, cache)
        if key not in seen:
            seen[key] = len(kept)
            kept.append(index)
        remap[index] = seen[key]
    if len(kept) == len(doc["meshes"]):
        return raw, {"status": "unchanged", "reason": "no complete byte-identical meshes", "before": before, "after": before}
    out = copy.deepcopy(doc)
    out["meshes"] = [out["meshes"][i] for i in kept]
    for node in out.get("nodes", []):
        if "mesh" in node:
            node["mesh"] = remap[node["mesh"]]
    used_accessors = set()
    for mesh in out["meshes"]:
        for primitive in mesh["primitives"]:
            used_accessors.update(primitive["attributes"].values())
            if "indices" in primitive:
                used_accessors.add(primitive["indices"])
    # These are the only accessor references in the admitted static subset.
    accessor_map = {old: new for new, old in enumerate(sorted(used_accessors))}
    out["accessors"] = [out["accessors"][i] for i in sorted(used_accessors)]
    for mesh in out["meshes"]:
        for primitive in mesh["primitives"]:
            primitive["attributes"] = {key: accessor_map[i] for key, i in primitive["attributes"].items()}
            if "indices" in primitive:
                primitive["indices"] = accessor_map[primitive["indices"]]
    used_views = {accessor["bufferView"] for accessor in out["accessors"]}
    used_views.update(image["bufferView"] for image in out.get("images", []) if "bufferView" in image)
    view_map = {old: new for new, old in enumerate(sorted(used_views))}
    out["bufferViews"] = [out["bufferViews"][i] for i in sorted(used_views)]
    for accessor in out["accessors"]:
        accessor["bufferView"] = view_map[accessor["bufferView"]]
    for image in out.get("images", []):
        if "bufferView" in image:
            image["bufferView"] = view_map[image["bufferView"]]
    new_binary = bytearray()
    for old in sorted(used_views):
        _, data = view_data(doc, binary, old)
        new_binary.extend(b"\0" * (-len(new_binary) % 4))
        out["bufferViews"][view_map[old]]["byteOffset"] = len(new_binary)
        new_binary.extend(data)
    out["buffers"][0]["byteLength"] = len(new_binary)
    after = mesh_counts(out)
    if after["triangle_instances"] != before["triangle_instances"] or after["nodes_with_mesh"] != before["nodes_with_mesh"]:
        raise ValueError("Sharing changed the source instance count")
    # Strong verification: for each explicit node, its complete original
    # geometry/material signature and every non-mesh node property must match.
    new_cache = {}
    compact_binary = bytes(new_binary)
    for old_node, new_node in zip(doc.get("nodes", []), out.get("nodes", [])):
        if {k:v for k,v in old_node.items() if k!="mesh"} != {k:v for k,v in new_node.items() if k!="mesh"}:
            raise ValueError("Sharing changed a source node")
        if "mesh" in old_node and mesh_signature(doc,binary,doc["meshes"][old_node["mesh"]],cache) != mesh_signature(out,compact_binary,out["meshes"][new_node["mesh"]],new_cache):
            raise ValueError("Sharing changed source geometry, attributes or material identity")
    for old_image, new_image in zip(doc.get("images", []), out.get("images", [])):
        if {k:v for k,v in old_image.items() if k!="bufferView"} != {k:v for k,v in new_image.items() if k!="bufferView"} or view_data(doc,binary,old_image["bufferView"])[1] != view_data(out,compact_binary,new_image["bufferView"])[1]:
            raise ValueError("Sharing changed an embedded source texture")
    return pack_glb(out, compact_binary), {"status": "shared", "before": before, "after": after,
                                            "exact_node_geometry_verified": True}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("source", type=Path)
    p.add_argument("output", type=Path, help="New GLB file; existing files not overwritten")
    a = p.parse_args()
    raw, doc, binary = load_glb(a.source)
    optimized, report = optimize(raw, doc, binary)
    report.update(source_sha256=hashlib.sha256(raw).hexdigest(), output_sha256=hashlib.sha256(optimized).hexdigest(),
                  source_bytes=len(raw), output_bytes=len(optimized))
    report_path = Path(str(a.output) + ".json")
    if report_path.exists() or report_path.is_symlink():
        p.error("Report already exists")
    with a.output.open("xb") as f:
        f.write(optimized)
    with report_path.open("x", encoding="utf-8") as f:
        json.dump(report, f, indent=2); f.write("\n")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
