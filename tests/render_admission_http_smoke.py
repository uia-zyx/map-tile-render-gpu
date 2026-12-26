#!/usr/bin/env python3
"""Native GDAL CPU render, concurrent real HTTP requests, controlled fixture latency.
No user data or production DB; a wrapper gates execution of the *real* GDAL
binary only for two temporary GeoTIFFs to make race assertions reproducible.
"""
import concurrent.futures
import io
import json
import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import zipfile
from PIL import Image

binary = Path(sys.argv[1]).resolve()

with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    Image.new("RGB", (32, 32), (60, 110, 150)).save(root / "source.png")
    for kind in ("bulk", "interactive"):
        subprocess.run(["gdal_translate", "-q", "-of", "GTiff", "-a_srs", "EPSG:3857",
                        "-a_ullr", "-20037508", "20037508", "20037508", "-20037508",
                        str(root / "source.png"), str(root / f"{kind}.tif")], check=True)
    (root / "fast.geojson").write_text(json.dumps({"type": "FeatureCollection", "features": [
        {"type": "Feature", "properties": {}, "geometry": {"type": "Point", "coordinates": [0, 0]}}
    ]}))
    (root / "config.json").write_text(json.dumps({"renderer": "cpu", "layers": [
        {"id": "bulk", "title": "Bulk raster", "kind": "raster", "path": "bulk.tif"},
        {"id": "interactive", "title": "Interactive raster", "kind": "raster", "path": "interactive.tif"},
        {"id": "fast", "title": "Fast vector", "kind": "geojson", "path": "fast.geojson"}
    ]}))
    wrapper = root / "gdalwarp"
    real = shutil.which("gdalwarp")
    assert real
    wrapper.write_text("#!/bin/sh\n"
        'for arg in "$@"; do\n'
        '  case "$arg" in\n'
        '    */bulk.tif|bulk.tif) touch "$MAP_TEST_ADMISSION_DIR/bulk.started"; while [ ! -f "$MAP_TEST_ADMISSION_DIR/bulk.release" ]; do sleep 0.02; done;;\n'
        '    */interactive.tif|interactive.tif) touch "$MAP_TEST_ADMISSION_DIR/interactive.started"; while [ ! -f "$MAP_TEST_ADMISSION_DIR/interactive.release" ]; do sleep 0.02; done;;\n'
        '  esac\n'
        'done\n'
        f'exec "{real}" "$@"\n')
    wrapper.chmod(0o755)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    env = dict(os.environ, PATH=f"{root}:{os.environ['PATH']}", MAP_TEST_ADMISSION_DIR=str(root),
               MAP_CONFIG=str(root / "config.json"), MAP_BIND=f"127.0.0.1:{port}",
               MAP_RENDERER="cpu", MAP_RENDER_MAX_ACTIVE="2", MAP_RENDER_MAX_QUEUED="2",
               MAP_RENDER_QUEUE_WAIT_MS="2500", MAP_RENDER_INTERACTIVE_BURST="2",
               MAP_LOG_LEVEL="debug", MAP_LOG_FORMAT="json",
               MAP_DISK_TILE_CACHE_MODE="off", MAP_POSTGIS_PARENT_ZOOM="14",
               MAP_POSTGIS_PARENT_DISK_DIR=str(root/"parent-cache"), MAP_POSTGIS_QUERY_CACHE_EPOCH="admission-local-fixture")
    env.pop("RUST_LOG",None)
    rejected_ids={}
    base = f"http://127.0.0.1:{port}"
    def call(path, payload=None):
        data = json.dumps(payload).encode() if payload is not None else None
        req = urllib.request.Request(base + path, data=data,
                                      headers={"Content-Type": "application/json"} if data else {})
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                return resp.status, resp.headers, resp.read()
        except urllib.error.HTTPError as error:
            return error.code, error.headers, error.read()
    def health():
        status, _, raw = call("/healthz")
        assert status == 200
        return json.loads(raw)["render_admission"]
    def until(pred, timeout=5):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            try:
                if pred(): return
            except OSError:
                pass
            time.sleep(.025)
        raise AssertionError("admission state not reached")
    def payload(layer):
        return {"zoom": 0, "tile_range": {"x_min":0,"x_max":0,"y_min":0,"y_max":0},
                "layers": [{"id": layer}], "renderer": "cpu"}
    def check_rejection(result, status, code):
        actual, headers, raw = result
        assert actual == status, (actual, raw[:200])
        assert headers["Retry-After"] == "1"
        assert headers["X-Map-Error-Code"] == code
        assert json.loads(raw)["code"] == code
        rejected_ids.setdefault(code,[]).append(int(headers["X-Map-Request-Id"]))
    with (root / "server.log").open("wb") as log:
        proc = subprocess.Popen([str(binary)], cwd=root, env=env, stdout=log, stderr=log)
        pool = concurrent.futures.ThreadPoolExecutor(max_workers=5)
        try:
            until(lambda: health()["max_queued"] == 2, 15)
            first_bulk = pool.submit(call, "/exports/xyz", payload("bulk"))
            until(lambda: (root / "bulk.started").exists())
            first_interactive = pool.submit(call, "/tiles/interactive/0/0/0.png")
            until(lambda: (root / "interactive.started").exists())
            assert health()["active"] == 2 and health()["active_bulk"] == 1
            # A real disconnected, still-queued HTTP request must not execute.
            sock = socket.create_connection(("127.0.0.1", port), timeout=2)
            sock.sendall(f"GET /tiles/fast/1/0/0.png HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n".encode())
            until(lambda: health()["queued_interactive"] == 1)
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
            sock.close()
            until(lambda: health()["cancelled_queued"] == 1, 2)
            assert health()["queued_interactive"] == 0
            timeout_tile=pool.submit(call,"/tiles/fast/1/1/1.png")
            until(lambda: health()["queued_interactive"] == 1)
            check_rejection(timeout_tile.result(timeout=8),503,"render_queue_timeout")
            bulk_wait = pool.submit(call, "/exports/xyz", payload("fast"))
            until(lambda: health()["queued_bulk"] == 1)
            fast_wait = pool.submit(call, "/tiles/fast/0/0/0.png")
            until(lambda: health()["queued_interactive"] == 1)
            check_rejection(call("/tiles/fast/1/1/1.png"), 429, "render_queue_full")
            # Rendering interactive work proceeds while export is still blocked.
            (root / "interactive.release").touch()
            status, _, image = first_interactive.result(timeout=10)
            assert status == 200 and image.startswith(b"\x89PNG")
            status, _, fast = fast_wait.result(timeout=10)
            assert status == 200 and fast.startswith(b"\x89PNG")
            assert health()["active_bulk"] == 1
            assert not first_bulk.done()
            check_rejection(bulk_wait.result(timeout=8), 503, "render_queue_timeout")
            (root / "bulk.release").touch()
            status, _, archive = first_bulk.result(timeout=10)
            assert status == 200
            with zipfile.ZipFile(io.BytesIO(archive)) as z:
                assert z.testzip() is None
                assert json.loads(z.read("manifest.json"))["complete"] is True
            until(lambda: health()["active"] == 0)
            assert call("/tiles/fast/0/0/0.png")[-1] == fast
            state = health()
            assert state["rejected"] >= 1 and state["timed_out"] >= 1
            assert state["queued_bulk"] == 0 and state["queued_interactive"] == 0
            print("RENDER ADMISSION PASS: real native GDAL CPU cold work, queue capacity, retry status, cancellation, interactive reserve, timeout, complete ZIP and byte-identical recovery", state)
        finally:
            (root / "bulk.release").touch()
            (root / "interactive.release").touch()
            pool.shutdown(wait=True, cancel_futures=True)
            proc.terminate()
            proc.wait(timeout=10)
            log.flush()
            if not sys.exc_info()[0]:
                rows=[json.loads(line)["fields"] for line in (root/"server.log").read_text().splitlines() if line.strip() and line.startswith("{")]
                for code,ids in rejected_ids.items():
                    for rid in ids:
                        record=next(r for r in rows if r.get("request_id")==rid and r.get("message")=="request_complete")
                        assert record["error_class"]==code,(record,code)
                        if code=="render_queue_timeout":
                            assert record["queue_wait_ms"]>=2400,record
                            if record["operation"]=="tile":assert (record["tile_z"],record["tile_x"],record["tile_y"])==(1,1,1),record
            if sys.exc_info()[0]:
                print((root / "server.log").read_text(errors="replace")[-8000:])
