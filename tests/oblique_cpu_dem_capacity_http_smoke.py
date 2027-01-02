"""Actual CPU original-detail measured terrain + high-quality sunset.
Dense, distinct synthetic building footprints (no external data).
Usage: /usr/bin/python3 tests/oblique_cpu_dem_capacity_http_smoke.py BIN OUT
"""
import hashlib,json,math,os,socket,subprocess,sys,time
from pathlib import Path
from urllib.request import urlopen
from urllib.error import HTTPError

binary,out=(Path(p).resolve() for p in sys.argv[1:3])
out.mkdir(parents=True,exist_ok=True)
def write(path,value):path.write_text(json.dumps(value),encoding="utf-8")
def lonlat(x,y):return [math.degrees(x/6378137),math.degrees(math.atan(math.sinh(y/6378137)))]
# Single dense source with >180k original visible mesh triangles after DEM
# grounding. Small reference shares identical native renderer and camera.
features=[]
for j in range(150):
    for i in range(150):
        x=40+i*6.;y=-40-j*6.
        ring=[lonlat(a,b) for a,b in ((x,y),(x+2.6,y),(x+2.6,y+2.6),(x,y+2.6),(x,y))]
        features.append({"type":"Feature","properties":{"building":"yes","height":6},"geometry":{"type":"Polygon","coordinates":[ring]}})
style={"fill":[.6,.45,.32,1],"generalize":False,"scene3d":{"role":"building","fixed_height_m":6,"source_detail":True}}
layers=[]
for name,rows in (("reference",features[:700]),("dense",features)):
    write(out/(name+".geojson"),{"type":"FeatureCollection","features":rows})
    layers.append({"id":name,"title":name,"kind":"geojson","path":name+".geojson","visible":True,"style":style})
write(out/"config.json",{"renderer":"cpu","layers":layers})
subprocess.run(["gdal_create","-q","-of","GTiff","-ot","Float32","-outsize","128","128","-burn","100",
                "-a_srs","EPSG:4326","-a_ullr","-.03",".03",".03","-.03",str(out/"dem.tif")],check=True)
write(out/"dem-registry.json",[{"id":"fixture","title":"Synthetic measured DEM fixture","path":"dem.tif","target_epsg":32631,"units":"metres","surface_kind":"dtm"}])
with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
env.update(MAP_CONFIG=str(out/"config.json"),MAP_DEM_CONFIG=str(out/"dem-registry.json"),MAP_RENDERER="cpu",MAP_OBLIQUE_BACKEND="cpu",MAP_BIND=f"127.0.0.1:{port}",
           MAP_PROJECTS_DIR=str(out/"projects"),MAP_AI_ENABLE="0",MAP_LOG_LEVEL="debug",MAP_LOG_FORMAT="json",MAP_DISK_TILE_CACHE_MODE="off")
base=f"http://127.0.0.1:{port}";results={}
with (out/"server.log").open("wb") as log:
    proc=subprocess.Popen([str(binary)],cwd=out,env=env,stdout=log,stderr=subprocess.STDOUT)
    try:
        for _ in range(500):
            assert proc.poll() is None
            try:
                with urlopen(base+"/healthz",timeout=1) as r:
                    if json.load(r)["status"]=="ok":break
            except OSError:pass
            time.sleep(.1)
        else:raise AssertionError("renderer not ready")
        for name in ("reference","dense"):
            url=base+"/tiles3d/15/16384/16384.png?dem=registry:fixture&lighting=sunset&quality=high&light_quality=2&tilt=0&azimuth=135&layers="+name
            started=time.monotonic()
            try:
                with urlopen(url,timeout=120) as r:
                    raw=r.read();headers={k.lower():v for k,v in r.headers.items() if k.lower().startswith("x-map-3d")}
                    results[name]={"status":r.status,"seconds":time.monotonic()-started,"sha256":hashlib.sha256(raw).hexdigest(),"headers":headers}
                    (out/(name+".png")).write_bytes(raw)
            except HTTPError as e:
                results[name]={"status":e.code,"error":e.read().decode(errors="replace")}
            print(name,results[name],flush=True)
    finally:proc.terminate();proc.wait(timeout=10)
records=[]
for line in (out/"server.log").read_text().splitlines():
    try:record=json.loads(line)
    except ValueError:continue
    fields=record.get("fields",{})
    if fields.get("message")=="oblique 3D render":records.append(fields)
results["native_render_receipts"]=records
write(out/"metrics.json",results)
assert results["reference"]["status"]==200,results["reference"]
assert results["dense"]["status"]==200,results["dense"]
assert results["dense"]["headers"]["x-map-3d-detail-profile"]=="full",results["dense"]
assert results["dense"]["headers"]["x-map-3d-terrain"]=="dem"
assert results["dense"]["headers"]["x-map-3d-aa-samples"]=="4",results["dense"]
assert len(records)==2 and records[-1]["triangles"]>180_000 and records[-1]["buildings"]==22500,records
print("Measured terrain sunset high-quality CPU admitted all 22,500 original buildings:",records[-1]["triangles"],"triangles",flush=True)
