"""Synthetic explicit-placement fixture using RustMap's pinned model registry (not a native tile)."""
import argparse
import hashlib
import json
import math
from pathlib import Path
import struct

from share_meshes import pack_glb

REGISTRY = Path(__file__).resolve().parents[3] / "src/engine/scene_assets"
ASSETS = ("oak", "house_a", "sedan", "streetlight")


def linear(value):
    s = value / 255
    return s / 12.92 if s <= .04045 else ((s + .055) / 1.055) ** 2.4


def normal(a, b, c):
    u = [b[i]-a[i] for i in range(3)]
    v = [c[i]-a[i] for i in range(3)]
    n = [u[1]*v[2]-u[2]*v[1], u[2]*v[0]-u[0]*v[2], u[0]*v[1]-u[1]*v[0]]
    length = math.sqrt(sum(x*x for x in n))
    return [x/length for x in n] if length else [0.,1.,0.]


def template(name):
    raw = (REGISTRY / f"{name}.json").read_bytes()
    model = json.loads(raw)
    # Match the registry's metre-normalized source geometry, convert Z-up to glTF Y-up.
    vertices = [(x/4096,z/4096,-y/4096) for x,y,z in model["vertices"]]
    pos, norm, color = [], [], []
    for a,b,c,palette in model["faces"]:
        triangle = vertices[a],vertices[b],vertices[c]
        # Preserve registry triangles, including any original degenerate faces.
        pos.extend(triangle)
        norm.extend([normal(*triangle)]*3)
        color.extend([[linear(v) for v in model["colors"][palette]]]*3)
    return (pos,norm,color),hashlib.sha256(raw).hexdigest()


def fixture():
    provenance = {v["id"]: v for v in json.loads((REGISTRY/"provenance.json").read_text())["assets"]}
    templates, sources = {}, {}
    for name in ASSETS:
        templates[name], sha = template(name)
        record = provenance[name]
        if sha != record["generated_sha256"] or record["license"] != "CC0-1.0":
            raise ValueError(f"Pinned registry provenance mismatch: {name}")
        sources[name] = {"creator":record["creator"],"license":record["license"],"source":record["official_page"],"registry_sha256":sha}
    doc={"asset":{"version":"2.0","generator":"RustMap Studio synthetic explicit-instance fixture"},
         "scene":0,"scenes":[{"nodes":[]}],"nodes":[],"meshes":[],"accessors":[],"bufferViews":[],"buffers":[{"byteLength":0}],
         "materials":[{"doubleSided":True,"pbrMetallicRoughness":{"baseColorFactor":[1,1,1,1],"roughnessFactor":.9,"metallicFactor":0}}],
         "extras":{"fixture":"Synthetic explicit placements of pinned registry meshes; not mapped objects, native live geometry or satellite imagery","source_registry":sources}}
    binary = bytearray()
    def add_mesh(name, data):
        attrs={}
        for semantic, values in zip(("POSITION","NORMAL","COLOR_0"),data):
            raw=b"".join(struct.pack("<3f",*v) for v in values)
            view=len(doc["bufferViews"])
            doc["bufferViews"].append({"buffer":0,"byteOffset":len(binary),"byteLength":len(raw),"target":34962})
            binary.extend(raw)
            accessor={"bufferView":view,"componentType":5126,"count":len(values),"type":"VEC3"}
            if semantic=="POSITION":
                accessor["min"]=[min(v[i] for v in values) for i in range(3)]
                accessor["max"]= [max(v[i] for v in values) for i in range(3)]
            attrs[semantic]=len(doc["accessors"]);doc["accessors"].append(accessor)
        mesh=len(doc["meshes"])
        doc["meshes"].append({"name":name,"primitives":[{"attributes":attrs,"material":0}]})
        return mesh
    def node(name,index,position,height,angle=0):
        # Each explicit node intentionally references its own duplicated mesh for A/B.
        mesh=add_mesh(name,templates[name])
        doc["scenes"][0]["nodes"].append(len(doc["nodes"]))
        doc["nodes"].append({"name":f"{name}-{index}","mesh":mesh,"translation":list(position),"scale":[height]*3,
                             "rotation":[0, math.sin(angle/2), 0, math.cos(angle/2)],"extras":{"asset_id":name,"placement":"synthetic explicit fixture"}})
    for y in range(8):
        for x in range(8):
            i=y*8+x
            node("oak",i,(x*10-40,0,y*10-50),7+(i%3)*.65,i*.43)
    for i in range(8):
        node("house_a",i,(i*12-40,0,45),5.5+(i%2),math.pi/2*(i%2))
        node("sedan",i,(i*10-37,0,28),1.5,math.pi/2)
    for i in range(16):
        node("streetlight",i,(i*5.5-40,0,35),4,math.pi/2)
    # Synthetic ground, one non-repeated mesh (two triangles).
    vertices=[(-55,0,-65),(-55,0,65),(55,0,65),(-55,0,-65),(55,0,65),(55,0,-65)]
    mesh=add_mesh("fixture-ground",(vertices,[(0,1,0)]*6,[[.13,.16,.11]]*6))
    doc["scenes"][0]["nodes"].append(len(doc["nodes"]))
    doc["nodes"].append({"name":"fixture-ground","mesh":mesh})
    doc["buffers"][0]["byteLength"]=len(binary)
    return pack_glb(doc,bytes(binary))


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("output",type=Path)
    a=p.parse_args()
    with a.output.open("xb") as f:f.write(fixture())


if __name__=="__main__":
    main()
