import json
from pathlib import Path
import tempfile
import threading
import unittest
import urllib.error
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from local_job import canonical, digest, expected_files, fetch_scene, scene_request, verify_job
from test_render import encoded_glb


class RequestTests(unittest.TestCase):
    def test_scoped_url(self):
        self.assertEqual(scene_request(8082, "scene-aerial", 17, 68240, 47792, ["forest", "buildings"], "registry:regional-dem"),
                         "http://127.0.0.1:8082/api/projects/scene-aerial/scene3d/17/68240/47792/model.glb?dem=registry%3Aregional-dem&layers=forest%2Cbuildings")

    def test_bad_values(self):
        for project, z, x, layers, dem in [("../private",17,1,[],"auto"), ("/other",17,1,[],"auto"),
                                          (None,10,1,[],"auto"), (None,17,1<<17,[],"auto"),
                                          (None,17,1,["a","a"],"auto"), (None,17,1,["a&x=3"],"auto"),
                                          (None,17,1,[],"project:../../dem.tif")]:
            with self.subTest(project=project,z=z,x=x,layers=layers,dem=dem), self.assertRaises(ValueError):
                scene_request(8082, project, z, x, 1, layers, dem)


class FetchTests(unittest.TestCase):
    def setUp(self):
        self.doc = {"asset": {"version": "2.0", "generator": "RustMap Studio test"}, "meshes": [{}]}
        self.body = encoded_glb(self.doc)
        outer = self
        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                if "scene-redirect" in self.path:
                    self.send_response(302)
                    self.send_header("Location", "http://127.0.0.1:1/not-here")
                    self.end_headers(); return
                self.send_response(200)
                self.send_header("Content-Type", "model/gltf-binary" if "scene-html" not in self.path else "text/html")
                self.send_header("Content-Length", str(len(outer.body)))
                self.send_header("X-Map-3D-Terrain-Surface", "dsm")
                self.end_headers()
                try:
                    self.wfile.write(outer.body)
                except BrokenPipeError:
                    pass
            def log_message(self, *args):
                pass
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.temp = tempfile.TemporaryDirectory()
        self.path = Path(self.temp.name) / "scene.glb"
    def tearDown(self):
        self.server.shutdown(); self.server.server_close(); self.thread.join()
        self.temp.cleanup()
    def url(self, project):
        return scene_request(self.server.server_port, project, 17, 1, 2)
    def test_fetch_metadata(self):
        out = fetch_scene(self.url("scene-ok"), self.path, 1024, 5)
        self.assertEqual(out["sha256"],digest(self.path))
        self.assertEqual(out["headers"]["x-map-3d-terrain-surface"],"dsm")
    def test_redirect_refused(self):
        with self.assertRaises(urllib.error.HTTPError) as err:
            fetch_scene(self.url("scene-redirect"),self.path,1024,5)
        self.assertEqual(err.exception.code,302)
    def test_wrong_mime(self):
        with self.assertRaisesRegex(ValueError,"GLB response"):
            fetch_scene(self.url("scene-html"),self.path,1024,5)
    def test_transfer_capacity(self):
        with self.assertRaisesRegex(ValueError,"transfer capacity"):
            fetch_scene(self.url("scene-ok"),self.path,5,5)
        self.assertFalse(self.path.exists())
    def test_other_local_route_refused(self):
        with self.assertRaisesRegex(ValueError,"scene GLB route"):
            fetch_scene(f"http://127.0.0.1:{self.server.server_port}/admin/delete",self.path,1024,5)
    def test_remote_refused(self):
        with self.assertRaisesRegex(ValueError,"127.0.0.1"):
            fetch_scene("https://example.com/anything",self.path,1024,5)


class CacheTests(unittest.TestCase):
    def test_changed_artifact_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d); names=expected_files("cycles")
            for name in names:
                path=root/name;path.parent.mkdir(parents=True,exist_ok=True);path.write_bytes(name.encode())
            identity={"source_sha256":"test"}
            (root/"manifest.json").write_bytes(canonical({"status":"rendered","identity":identity,"files":{name:digest(root/name) for name in names}}))
            verify_job(root,identity,names)
            (root/"result/cycles.png").write_bytes(b"not the original")
            with self.assertRaisesRegex(ValueError,"artifact"):
                verify_job(root,identity,names)


if __name__ == "__main__":
    unittest.main()
