import json
from pathlib import Path
import struct
import tempfile
import unittest

from render import inspect_glb


def encoded_glb(doc):
    body = json.dumps(doc).encode()
    body += b" " * (-len(body) % 4)
    return struct.pack("<4sIII4s", b"glTF", 2, 20 + len(body), len(body), b"JSON") + body


class InputTests(unittest.TestCase):
    def test_self_contained(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d, "scene.glb")
            doc = {"asset": {"version": "2.0"}, "meshes": [{}]}
            p.write_bytes(encoded_glb(doc))
            self.assertEqual(inspect_glb(p), doc)

    def test_external_uri_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d, "scene.glb")
            p.write_bytes(encoded_glb({"meshes": [{}], "images": [{"uri": "https://example.com/image.jpg"}]}))
            with self.assertRaisesRegex(ValueError, "URI"):
                inspect_glb(p)

    def test_bad_header(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d, "scene.glb")
            p.write_bytes(b"not a glb")
            with self.assertRaisesRegex(ValueError, "Truncated"):
                inspect_glb(p)

    def test_empty_geometry(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d, "scene.glb")
            p.write_bytes(encoded_glb({"meshes": []}))
            with self.assertRaisesRegex(ValueError, "no mesh"):
                inspect_glb(p)


if __name__ == "__main__":
    unittest.main()
