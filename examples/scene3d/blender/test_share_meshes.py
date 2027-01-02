import base64
import json
from pathlib import Path
import struct
import tempfile
import unittest

from share_meshes import load_glb, optimize, pack_glb, view_data


def tiny(variation=None, single=False):
    doc={"asset":{"version":"2.0","generator":"RustMap Studio test"},"scene":0,"scenes":[{"nodes":[0,1]}],
         "nodes":[{"mesh":0,"translation":[0,0,0],"name":"a"},{"mesh":0 if single else 1,"translation":[4,0,-3],"rotation":[0,0,0,1],"name":"b"}],
         "meshes":[],"accessors":[],"bufferViews":[],"buffers":[{"byteLength":0}],
         "materials":[{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}],"textures":[{"source":0}],"images":[],"extras":{"source":"synthetic test"}}
    binary=bytearray()
    def add_view(raw,target=None):
        binary.extend(b"\0"*(-len(binary)%4));view=len(doc["bufferViews"])
        definition={"buffer":0,"byteOffset":len(binary),"byteLength":len(raw)}
        if target is not None: definition["target"]=target
        doc["bufferViews"].append(definition);binary.extend(raw);return view
    def add_accessor(raw,component,kind,count,target,more=None):
        n=len(doc["accessors"]);doc["accessors"].append({"bufferView":add_view(raw,target),"componentType":component,"type":kind,"count":count,**(more or {})});return n
    for i in range(1 if single else 2):
        pos=struct.pack("<9f",0,0,0,1,0,0,0,1,0)
        uv=struct.pack("<6f",0,0,1,0,0,.5 if variation=="uv" and i else 1)
        indices=struct.pack("<3H",0,1,2)
        material=0
        if variation=="material" and i:
            doc["materials"].append(doc["materials"][0].copy());material=1
        doc["meshes"].append({"name":"different" if variation=="name" and i else "template","primitives":[{
             "attributes":{"POSITION":add_accessor(pos,5126,"VEC3",3,34962,{"min":[0,0,0],"max":[1,1,0]}),
                           "TEXCOORD_0":add_accessor(uv,5126,"VEC2",3,34962)},
             "indices":add_accessor(indices,5123,"SCALAR",3,34963),"material":material}]})
    png=base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Y9ZofUAAAAASUVORK5CYII=")
    doc["images"].append({"mimeType":"image/png","bufferView":add_view(png)})
    doc["buffers"][0]["byteLength"]=len(binary)
    return pack_glb(doc,bytes(binary)),doc,bytes(binary)


class ExactTests(unittest.TestCase):
    def test_share_and_preserve_indexed_uv_texture(self):
        raw,doc,binary=tiny()
        out,report=optimize(raw,doc,binary)
        self.assertEqual(report["before"]["referenced_unique_meshes"],2)
        self.assertEqual(report["after"]["referenced_unique_meshes"],1)
        self.assertEqual(report["after"]["triangle_instances"],2)
        self.assertTrue(report["exact_node_geometry_verified"])
        self.assertLess(len(out),len(raw))
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/"shared.glb";p.write_bytes(out)
            new,shared,packed=load_glb(p)
            for old_node,new_node in zip(doc["nodes"],shared["nodes"]):
                self.assertEqual({k:v for k,v in old_node.items() if k!="mesh"},{k:v for k,v in new_node.items() if k!="mesh"})
            self.assertEqual(shared["materials"],doc["materials"])
            self.assertEqual(shared["textures"],doc["textures"])
            self.assertEqual(shared["extras"],doc["extras"])
            self.assertEqual(view_data(doc,binary,doc["images"][0]["bufferView"])[1],view_data(shared,packed,shared["images"][0]["bufferView"])[1])
            again, report=optimize(new,shared,packed)
            self.assertEqual(again,out)
            self.assertEqual(report["status"],"unchanged")

    def test_different_uv_or_material_or_name_not_shared(self):
        for variant in ("uv","material","name"):
            with self.subTest(variant=variant):
                raw,doc,binary=tiny(variant)
                out,report=optimize(raw,doc,binary)
                self.assertEqual(out,raw)
                self.assertEqual(report["status"],"unchanged")

    def test_already_shared_noop(self):
        raw,doc,binary=tiny(single=True)
        out,report=optimize(raw,doc,binary)
        self.assertEqual(out,raw)
        self.assertEqual(report["before"]["nodes_with_mesh"],2)
        self.assertEqual(report["after"]["triangle_instances"],2)

    def test_extensions_not_rewritten(self):
        raw,doc,binary=tiny()
        doc["extensionsUsed"]=["EXT_mesh_gpu_instancing"]
        with self.assertRaisesRegex(ValueError,"Unsupported GLB features"):
            optimize(raw,doc,binary)

    def test_numeric_custom_extras_not_rewritten(self):
        raw,doc,binary=tiny();doc["nodes"][0]["extras"]={"customRef":1}
        with self.assertRaisesRegex(ValueError,"Numeric application extras"):
            optimize(raw,doc,binary)

    def test_interleaved_not_rewritten(self):
        raw,doc,binary=tiny();doc["bufferViews"][0]["byteStride"]=16
        with self.assertRaisesRegex(ValueError,"Interleaved"):
            optimize(raw,doc,binary)


if __name__ == "__main__":
    unittest.main()
