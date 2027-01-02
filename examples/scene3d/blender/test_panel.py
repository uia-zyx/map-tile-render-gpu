import json
from pathlib import Path
import tempfile
import threading
import unittest
import urllib.error
import urllib.request
from http.server import ThreadingHTTPServer

from panel import Handler, Operator, validate_payload


def payload():
    return {"z": 16, "x": 34119, "y": 23896, "project": None, "layers": ["forest"], "dem": "auto",
            "engine": "cycles", "device": "cpu", "denoise": False, "view": "nadir", "size": 512,
            "samples": 16, "fresh": False}


class ValidationTests(unittest.TestCase):
    def test_valid(self):
        data = payload()
        self.assertEqual(validate_payload(data, 8082), data)

    def test_unknown_options_and_wrong_types(self):
        for change in ({"script": "/tmp/shell.py"}, {"job_root": "/tmp"}, {"url": "https://bad.example"},
                       {"x": True}, {"device": "anything"}, {"project": "../private"},
                       {"layers": ["x&bad=1"]}, {"dem": "project:../../dem.tif"}, {"samples": 0}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                validate_payload({**payload(), **change}, 8082)


class HTTPTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        operator = Operator(Path(self.temp.name), 8082, 128, 10, 60)
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.host = f"127.0.0.1:{self.server.server_port}"
        self.server.token = "test_token"
        self.server.operator = operator
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.base = f"http://{self.server.host}"
    def tearDown(self):
        self.server.operator.close()
        self.server.shutdown(); self.server.server_close(); self.thread.join()
        self.temp.cleanup()
    def call(self, path, *, token=None, origin=None, host=None, body=None):
        headers = {}
        if token is not None:
            headers["Authorization"] = f"Bearer {token}"
        if origin is not None:
            headers["Origin"] = origin
        if host is not None:
            headers["Host"] = host
        raw = None
        if body is not None:
            headers["Content-Type"] = "application/json"
            raw = json.dumps(body).encode()
        try:
            response = urllib.request.urlopen(urllib.request.Request(self.base+path,data=raw,headers=headers),timeout=5)
        except urllib.error.HTTPError as error:
            response = error
        with response:
            return response.status, dict(response.headers), response.read()
    def test_static_page_is_inert_without_token(self):
        status,headers,body=self.call("/")
        self.assertEqual(status,200)
        self.assertIn(b"Blender Lab",body)
        self.assertNotIn(b"test_token",body)
        self.assertIn("frame-ancestors 'none'",headers["Content-Security-Policy"])
        self.assertEqual(headers["Cache-Control"],"no-store")
    def test_api_requires_token(self):
        for path in ("/api/job","/api/capabilities","/api/job/"+"a"*32+"/preview/cycles"):
            with self.subTest(path=path):
                self.assertEqual(self.call(path)[0],401)
        self.assertEqual(self.call("/api/job",token="wrong")[0],401)
    def test_host_rejected(self):
        self.assertEqual(self.call("/",host="evil.example")[0],403)
    def test_cross_origin_mutation_rejected(self):
        self.assertEqual(self.call("/api/job",token="test_token",origin="https://evil.example",body=payload())[0],403)
        self.assertEqual(self.server.operator.status()["state"],"idle")
    def test_capability_is_not_gpu_claim(self):
        status,headers,body=self.call("/api/capabilities",token="test_token")
        self.assertEqual(status,200)
        self.assertFalse(json.loads(body)["physical_gpu_verified"])
        self.assertNotIn("Access-Control-Allow-Origin",headers)
    def test_invalid_body_no_job(self):
        self.assertEqual(self.call("/api/job",token="test_token",origin=self.base,body={**payload(),"command":"arbitrary"})[0],400)
        self.assertEqual(self.server.operator.status()["state"],"idle")
    def test_preview_route_no_arbitrary_path(self):
        self.assertEqual(self.call("/api/job/"+"a"*32+"/preview/../../secret",token="test_token")[0],404)
    def test_cancel_wrong_job(self):
        self.assertEqual(self.call("/api/job/cancel",token="test_token",origin=self.base,body={"id":"a"*32})[0],409)


if __name__ == "__main__":
    unittest.main()
