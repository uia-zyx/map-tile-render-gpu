"""Reproduce regional DEM halo and legacy asset model regression (Cycles CPU).
Usage: python3 tests/blender_regional_nadir_http_smoke.py BIN OUT [BLENDER]
Requires gdal_create and Blender; no network or user data.
"""
import hashlib, json, math, os, socket, struct, subprocess, sys, time
from pathlib import Path
from urllib.request import urlopen
from urllib.error import HTTPError

binary, out = (Path(p).resolve() for p in sys.argv[1:3])
blender = Path(sys.argv[3] if len(sys.argv) > 3 else "/usr/bin/blender").resolve()
out.mkdir(parents=True, exist_ok=True)
def write(path, value):
    path.write_text(json.dumps(value), encoding="utf-8")
def lonlat(x, y):
    return [math.degrees(x / 6378137), math.degrees(math.atan(math.sinh(y / 6378137)))]
features = []
for j in range(40):
    for i in range(40):
        x, y = 5 + i * 6., -5 - j * 6.
        ring = [lonlat(a,b) for a,b in ((x,y),(x+2.6,y),(x+2.6,y+2.6),(x,y+2.6),(x,y))]
        features.append({"type":"Feature","properties":{"building":"yes","height":6},"geometry":{"type":"Polygon","coordinates":[ring]}})
style = {"fill":[.6,.45,.32,1],"generalize":False,"scene3d":{"role":"building","fixed_height_m":6,"source_detail":True}}
write(out/"dense.geojson", {"type":"FeatureCollection","features":features})
trees=[{"type":"Feature","properties":{"natural":"tree"},"geometry":{"type":"Point","coordinates":lonlat(2+i*2.,-2-j*2.)}} for j in range(60) for i in range(60)]
write(out/"trees.geojson",{"type":"FeatureCollection","features":trees})
tree_style={"fill":[.2,.4,.25,1],"scene3d":{"role":"tree","source_detail":True,"assets":{"asset":"oak","placement":"points","height_m":3,"min_zoom":10,"detail_zoom":20}}}
write(out/"config.json", {"renderer":"cpu","layers":[{"id":"dense","title":"Dense synthetic buildings","kind":"geojson","path":"dense.geojson","visible":True,"style":style},{"id":"trees","title":"3600 mapped synthetic tree anchors","kind":"geojson","path":"trees.geojson","visible":True,"style":tree_style}]})
subprocess.run(["gdal_create","-q","-of","GTiff","-ot","Float32","-outsize","128","128","-burn","100",
                "-a_srs","EPSG:4326","-a_ullr","-.03",".03",".03","-.03",str(out/"dem.tif")],check=True)
# One faraway ridge in the same source, unrelated to the local camera and
# several kilometres distant. Old global halo captured it for every z22 request.
subprocess.run(["/usr/bin/python3","-c","from osgeo import gdal; import numpy as np; d=gdal.Open("+repr(str(out/"dem.tif"))+",gdal.GA_Update); d.GetRasterBand(1).WriteArray(np.full((20,20),4900,dtype=np.float32),0,0);d.FlushCache()"],check=True)
write(out/"dem-registry.json", [{"id":"fixture","title":"Synthetic DTM","path":"dem.tif","target_epsg":32631,"units":"metres","surface_kind":"dtm"}])
with socket.socket() as sock:
    sock.bind(("127.0.0.1",0)); port=sock.getsockname()[1]
env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
env.update(MAP_CONFIG=str(out/"config.json"),MAP_DEM_CONFIG=str(out/"dem-registry.json"),MAP_RENDERER="cpu",MAP_OBLIQUE_BACKEND="cpu",
           MAP_BIND=f"127.0.0.1:{port}",MAP_PROJECTS_DIR=str(out/"projects"),MAP_AI_ENABLE="0",MAP_LOG_LEVEL="debug",MAP_LOG_FORMAT="json",
           MAP_DISK_TILE_CACHE_MODE="off",MAP_REQUIRE_HARDWARE_GPU="0",MAP_BLENDER_ENABLE="1",MAP_BLENDER_DEVICE="cpu",
           MAP_BLENDER_EXECUTABLE=str(blender),MAP_BLENDER_TIMEOUT_SECS="180",TMPDIR=str(out))
base=f"http://127.0.0.1:{port}"; results={}
with (out/"server.log").open("wb") as log:
    proc=subprocess.Popen([str(binary)],cwd=out,env=env,stdout=log,stderr=subprocess.STDOUT)
    try:
        for _ in range(500):
            assert proc.poll() is None
            try:
                with urlopen(base+"/healthz",timeout=1) as r:
                    if json.load(r)["status"]=="ok": break
            except OSError: pass
            time.sleep(.1)
        else: raise AssertionError("renderer not ready")
        for z,x,y in [(14,8192,8192),(18,131072,131072),(22,2097152,2097152)]:
            url=base+f"/tiles3d/{z}/{x}/{y}.png?dem=registry:fixture&renderer=cycles&blender_samples=1&sensor=optical&gsd_cm=70&blur=1&haze=5&noise=2&noise_kind=2&lighting=day&tilt=0&azimuth=135&layers=dense,trees"
            start=time.monotonic()
            try:
                with urlopen(url,timeout=240) as r:
                    raw=r.read(); headers={k.lower():v for k,v in r.headers.items()}
                    results[str(z)]={"status":r.status,"seconds":time.monotonic()-start,"sha256":hashlib.sha256(raw).hexdigest(),"headers":headers}
                    (out/f"z{z}.png").write_bytes(raw)
                    assert raw.startswith(b"\x89PNG\r\n\x1a\n") and struct.unpack(">II",raw[16:24])==(256,256)
            except HTTPError as e:
                results[str(z)]={"status":e.code,"error":e.read().decode(errors="replace")}
            print(z,results[str(z)],flush=True)
    finally:
        proc.terminate(); proc.wait(timeout=15)
records=[]
for line in (out/"server.log").read_text().splitlines():
    try: fields=json.loads(line).get("fields",{})
    except ValueError: continue
    if fields.get("message")=="Blender source mesh exported": records.append(fields)
results["projected_exports"]=records
write(out/"metrics.json",results)
for z in (14,18,22):
    r=results[str(z)]
    assert r.get("status")==200,r
    assert r["headers"]["x-map-3d-backend"]=="blender-cycles",r
    assert int(r["headers"]["x-map-3d-source-faces"])>0,r
assert len(records)==3,records
assert records[0]["asset_instances"]==3600,records
assert records[1]["asset_instances"]==3600,records
assert 0<records[2]["asset_instances"]<3600,records
assert records[2]["visibility_culled_features"]>0,records
print("Regional nadir z14/18/22 retained all 3600 mapped anchors in visible overview; z22 kept contributing local geometry",flush=True)
