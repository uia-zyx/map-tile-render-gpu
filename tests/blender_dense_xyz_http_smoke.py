"""Reproduce the fixed 180k Blender XYZ regression (actual Cycles CPU).
Usage: python3 tests/blender_dense_xyz_http_smoke.py BIN OUT [BLENDER]
Requires gdal_create, Blender and Pillow; no network or user data.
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
for j in range(150):
    for i in range(150):
        x, y = 40 + i * 6., -40 - j * 6.
        ring = [lonlat(a,b) for a,b in ((x,y),(x+2.6,y),(x+2.6,y+2.6),(x,y+2.6),(x,y))]
        features.append({"type":"Feature","properties":{"building":"yes","height":6},"geometry":{"type":"Polygon","coordinates":[ring]}})
style = {"fill":[.6,.45,.32,1],"generalize":False,"scene3d":{"role":"building","fixed_height_m":6,"source_detail":True}}
write(out/"dense.geojson", {"type":"FeatureCollection","features":features})
write(out/"config.json", {"renderer":"cpu","layers":[{"id":"dense","title":"Dense synthetic buildings","kind":"geojson","path":"dense.geojson","visible":True,"style":style}]})
subprocess.run(["gdal_create","-q","-of","GTiff","-ot","Float32","-outsize","128","128","-burn","100",
                "-a_srs","EPSG:4326","-a_ullr","-.03",".03",".03","-.03",str(out/"dem.tif")],check=True)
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
        for z,x,y in [(13,4096,4096),(21,1048578,1048601)]:
            url=base+f"/tiles3d/{z}/{x}/{y}.png?dem=registry:fixture&renderer=cycles&blender_samples=4&sensor=optical&gsd_cm=70&blur=1&haze=5&noise=2&noise_kind=2&lighting=day&tilt=0&azimuth=135&layers=dense"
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
for z in (13,21):
    r=results[str(z)]
    assert r.get("status")==200,r
    assert r["headers"]["x-map-3d-backend"]=="blender-cycles",r
    assert int(r["headers"]["x-map-3d-source-faces"])>0,r
assert len(records)==2 and records[0]["buildings"]==22500 and records[0]["mesh_triangles"]>180_000,records
# Independently compute the conservative local shadow candidate set: flat
# 100m DTM, fixed daytime sun, 6m building caster height, 311m upper
# receiver envelope. Include the 32px sensor halo, 2px projection margin
# and 8px receiver margin. No reliance on server reporting its own answer.
from PIL import Image
size=2*math.pi*6378137/2**21
m=size/256
left,top=2*size,-25*size
west,south=left-34*m,top-size-34*m
east,north=left+size+34*m,top+34*m
sx,sy=.48/.794,.37/.794
receiver=[west-8*m,south-8*m,east+311*sx+8*m,north+311*sy+8*m]
expected=0
visible_centers=[]
for j in range(150):
    for i in range(150):
        x,y=40+i*6.,-40-j*6.
        if x+2.6+6*sx>=receiver[0] and y+2.6+6*sy>=receiver[1] and x<=receiver[2] and y<=receiver[3]:
            expected+=1
        if left<x+1.3<left+size and top-size<y+1.3<top:
            visible_centers.append((int((x+1.3-left)/m),int((top-y-1.3)/m)))
assert expected==1015 and records[1]["buildings"]==expected,records
# Check the actual final PNG, not merely metadata: every independently
# expected visible roof center has the warm roof material instead of
# the gray-green underlying DTM. These nine centers are well inside roofs.
image=Image.open(out/"z21.png").convert("RGB")
assert len(visible_centers)==9
for x,y in visible_centers:
    r,g,b=image.getpixel((x,y))
    assert r-g>15 and r-b>20,(x,y,r,g,b)
print("Blender XYZ z13 rendered all 22,500 original buildings; z21 exact 1015 contributing buildings and all 9 visible roofs verified",flush=True)
