"""Native HTTP DEM smoke with an operator-provided geographic DEM + vector fixture.

Usage: python tests/oblique_terrain_http_smoke.py BIN FIXTURE OUT LON LAT [ZOOM]
FIXTURE must contain config.json and dem-registry.json. Copies it privately so
the revision check can change the copied file's metadata without editing input.
No fixture download or region import is performed by this test.
"""
import hashlib, json, math, os, shutil, socket, subprocess, sys, tempfile, time
from pathlib import Path
from urllib.request import urlopen
from PIL import Image
from io import BytesIO

binary, fixture, out = map(lambda value: Path(value).resolve(), sys.argv[1:4])
lon, lat = map(float, sys.argv[4:6])
z = int(sys.argv[6]) if len(sys.argv) > 6 else 16
out.mkdir(parents=True, exist_ok=True)
n = 1 << z
x, y = int((lon+180) / 360*n), int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
with socket.socket() as sock:
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
base = f"http://127.0.0.1:{port}"
with tempfile.TemporaryDirectory(prefix="rustmap-dem-http-") as directory:
    tmp = Path(directory)
    source = tmp/"fixture"
    shutil.copytree(fixture, source)
    registry = json.loads((source/"dem-registry.json").read_text())
    assert len(registry) == 1
    dem = source/registry[0]["path"]
    env = {k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
    env.update(MAP_CONFIG=str(source/"config.json"), MAP_DEM_CONFIG=str(source/"dem-registry.json"),
               MAP_RENDERER="cpu", MAP_OBLIQUE_BACKEND="cpu", MAP_BIND=f"127.0.0.1:{port}",
               MAP_AI_ENABLE="0", MAP_LOG_LEVEL="debug", MAP_PROJECTS_DIR=str(tmp/"projects"),
               MAP_DISK_TILE_CACHE_MODE="read-write", MAP_DISK_TILE_CACHE_DIR=str(tmp/"cache"),
               MAP_DISK_TILE_CACHE_EPOCH="terrain-http-smoke")
    def get(path):
        start = time.monotonic()
        with urlopen(base+path, timeout=100) as response:
            return response.read(), {k.lower():v for k,v in response.headers.items()}, (time.monotonic()-start)*1000
    with (out/"native-server.log").open("wb") as log:
        process = subprocess.Popen([str(binary)], cwd=source, env=env, stdout=log, stderr=subprocess.STDOUT)
        try:
            for _ in range(1200):
                assert process.poll() is None, "native renderer exited"
                try:
                    if json.loads(get("/healthz")[0])["status"]=="ok": break
                except OSError: pass
                time.sleep(0.1)
            else: raise AssertionError("renderer readiness")
            capabilities=json.loads(get("/tiles3d/capabilities")[0])
            assert capabilities["terrain_source"]=="project_or_registered_dem"
            path=f"/tiles3d/{z}/{x}/{y}.png?tilt=45&azimuth=135"
            measured,h,cold=get(path)
            assert h["x-map-3d-terrain"]=="dem" and h["x-map-3d-cache"]=="rendered"
            warm,h,warm_ms=get(path)
            assert warm==measured and h["x-map-3d-cache"]=="hit"
            sibling,h,sibling_ms=get(f"/tiles3d/{z}/{x^1}/{y}.png?tilt=45&azimuth=135")
            assert h["x-map-3d-cache"]=="hit"
            flat,h,flat_ms=get(path+"&dem=off")
            assert h["x-map-3d-terrain"]=="flat" and flat!=measured
            top,h,_=get(f"/tiles3d/{z}/{x}/{y}.png?tilt=0&azimuth=135")
            assert top!=measured and h["x-map-3d-terrain"]=="dem"
            im=Image.open(BytesIO(measured)).convert("RGBA")
            assert im.getchannel("A").getextrema()[1]==255
            no_data,h,_=get(f"/tiles3d/{z}/0/0.png?tilt=0&dem=registry:{registry[0]['id']}")
            assert Image.open(BytesIO(no_data)).convert("RGBA").getchannel("A").getextrema()==(0,0)
            old=dem.stat();os.utime(dem, ns=(old.st_atime_ns,old.st_mtime_ns+2_000_000_000))
            invalidated,h,revision_ms=get(path)
            assert invalidated==measured and h["x-map-3d-cache"]=="rendered", "DEM revision was reused"
            for name,data in [("dem-oblique",measured),("flat-oblique",flat),("dem-overhead",top),("dem-sibling",sibling),("dem-no-data",no_data)]:
                (out/f"{name}.png").write_bytes(data)
            metrics=dict(zxy=[z,x,y], registered_dem=registry[0]["id"], measured_sha256=hashlib.sha256(measured).hexdigest(),
                         flat_sha256=hashlib.sha256(flat).hexdigest(), dem_cold_ms=cold, dem_warm_ms=warm_ms,
                         sibling_ms=sibling_ms, flat_cold_ms=flat_ms, source_revision_invalidation_ms=revision_ms,
                         missing_data_transparent=True, same_source_render_byte_equal=True)
            print(json.dumps(metrics,indent=2));(out/"metrics.json").write_text(json.dumps(metrics,indent=2))
        finally:
            process.terminate()
            try: process.wait(timeout=10)
            except subprocess.TimeoutExpired: process.kill(); process.wait()
