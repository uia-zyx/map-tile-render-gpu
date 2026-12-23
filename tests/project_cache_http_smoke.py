"""Actual WMS cache regression: 32 layers * 4 tiles, real GDAL, no timing claim."""
import json
import os
import pathlib
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlencode
from urllib.request import Request, urlopen

binary = pathlib.Path(sys.argv[1]).resolve()
warp = shutil.which("gdalwarp")
translate = shutil.which("gdal_translate")
assert warp and translate, "GDAL CLI is required"
origin = 20037508.342789244

def call(base, path, body=None, method=None):
    data = json.dumps(body).encode() if body is not None else None
    with urlopen(Request(base + path, data=data,
                         headers={"Content-Type": "application/json"},
                         method=method or ("POST" if data is not None else "GET")), timeout=90) as r:
        assert r.status == 200
        return r.read()

with tempfile.TemporaryDirectory() as d:
    root = pathlib.Path(d)
    # A tiny georeferenced local raster and a real, off-window vector point.
    (root / "raster.pgm").write_bytes(b"P5\n4 4\n255\n" + bytes([140]) * 16)
    subprocess.run([translate, "-q", "-of", "GTiff", "-a_srs", "EPSG:4326",
                    "-a_ullr", "-20", "20", "20", "-20",
                    str(root / "raster.pgm"), str(root / "raster.tif")], check=True)
    (root / "point.geojson").write_text(json.dumps({"type": "FeatureCollection", "features": [
        {"type": "Feature", "properties": {}, "geometry": {"type": "Point", "coordinates": [170, 80]}}
    ]}))
    layers = [{"id": "relief", "title": "Raster", "kind": "raster", "path": "raster.tif"}]
    layers += [{"id": f"point-{i:02}", "title": f"Point {i}", "kind": "geojson", "path": "point.geojson"}
               for i in range(31)]
    (root / "config.json").write_text(json.dumps({"renderer": "cpu", "layers": layers}))

    # Count actual GDAL children, not timing. The trusted temporary CLI wrapper
    # only appends one byte per invocation and execs the real installed binary.
    wrapper = root / "bin"
    wrapper.mkdir()
    count = root / "warps"
    counter = wrapper / "gdalwarp"
    counter.write_text(f"#!/usr/bin/env python3\nimport os,sys\n"
                       f"fd=os.open({str(count)!r},os.O_WRONLY|os.O_CREAT|os.O_APPEND,0o600)\n"
                       f"os.write(fd,b'x');os.close(fd);os.execv({warp!r},[{warp!r},*sys.argv[1:]])\n")
    counter.chmod(0o700)

    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    base = f"http://127.0.0.1:{port}"
    env = dict(os.environ, PATH=str(wrapper) + os.pathsep + os.environ["PATH"],
               MAP_BIND=f"127.0.0.1:{port}", MAP_CONFIG=str(root / "config.json"),
               MAP_RENDERER="cpu", MAP_AI_ENABLE="0", MAP_PROJECTS_DIR=str(root / "projects"),
               MAP_PATTERNS_DIR=str(root / "global-patterns"))
    env.pop("MAP_WEB_DIST", None)
    with (root / "server.log").open("w") as log:
        proc = subprocess.Popen([str(binary)], cwd=root, env=env, stdout=log, stderr=log)
        try:
            for _ in range(150):
                try:
                    call(base, "/healthz")
                    break
                except OSError:
                    assert proc.poll() is None
                    time.sleep(.1)
            else:
                raise AssertionError("renderer readiness timeout")
            draft = json.loads(call(base, "/api/projects/cache-a", {"title": "Cache A"}))["active"]
            q = urlencode({"SERVICE": "WMS", "VERSION": "1.1.1", "REQUEST": "GetMap",
                           "SRS": "EPSG:3857", "BBOX": f"{-origin/2},{-origin/2},{origin/2},{origin/2}",
                           "WIDTH":512, "HEIGHT":512, "LAYERS":",".join(x["id"] for x in layers),
                           "STYLES":"", "FORMAT":"image/png", "TRANSPARENT":"TRUE", "renderer":"cpu"})
            path = "/api/projects/cache-a/wms?" + q
            start = time.monotonic()
            cold = call(base, path)
            assert cold.startswith(b"\x89PNG\r\n\x1a\n")
            assert count.stat().st_size == 4, "cold WMS must warp four spatial tiles"
            warm = call(base, path)
            assert time.monotonic() - start < 30, "fixture crossed cache TTL; cannot measure capacity"
            assert warm == cold, "repeated WMS must preserve exact PNG"
            assert count.stat().st_size == 4, "warm 128-operation WMS must not regenerate GDAL tiles"

            # A different project and a newly activated snapshot must not reuse
            # even the identical configured source's cached tile bytes.
            xyz = "/tiles/relief/2/1/1.png?renderer=cpu"
            call(base, "/api/projects/cache-b", {"title":"Cache B"})
            call(base, "/api/projects/cache-b" + xyz)
            assert count.stat().st_size == 5, "PNG cache must be project scoped"
            draft["title"] = "Cache A activated"
            call(base, "/api/projects/cache-a", draft, "PUT")
            call(base, "/api/projects/cache-a" + xyz)
            assert count.stat().st_size == 6, "activating project must discard prior snapshot cache"
            print("Actual max-128 WMS: four GDAL warps cold, zero repeat, identical PNG; project and activation isolation PASS")
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
