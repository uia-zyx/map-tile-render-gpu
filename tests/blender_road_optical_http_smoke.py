"""Actual Blender viewport and live GLB road proof (synthetic geometry, no network).
python transport_roadoptical_smoke.py BIN OUT [BLENDER] [--expect-new]
"""
import json, math, os, socket, struct, subprocess, sys, time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen
from PIL import Image, ImageStat

binary,out=(Path(p).resolve() for p in sys.argv[1:3])
blender=Path(next((a for a in sys.argv[3:] if not a.startswith("--")),"/usr/bin/blender"))
expect_new="--expect-new" in sys.argv[3:]
out.mkdir(parents=True,exist_ok=True)
def write(path,value):path.write_text(json.dumps(value),encoding="utf-8")
R=6378137.
north=R*math.asinh(math.tan(math.radians(43.)))
def lonlat(x,y):return [math.degrees(x/R),math.degrees(math.atan(math.sinh(y/R)))]
roads=[
    {"y":170., "highway":"primary", "surface":"asphalt", "width":"12", "lanes":"3"},
    {"y":0., "highway":"residential", "surface":"asphalt", "width":"5.5", "lanes":"2"},
    {"y":-170., "highway":"track", "surface":"ground", "width":"3"},
    {"y":340., "highway":"service", "surface":"concrete", "width":"4"},
]
features=[{"type":"Feature","properties":{k:v for k,v in road.items() if k!="y"},"geometry":{"type":"LineString","coordinates":[lonlat(-1250.,north+road["y"]),lonlat(1250.,north+road["y"])]}} for road in roads]
write(out/"roads.geojson",{"type":"FeatureCollection","features":features})
style={"stroke":[.42,.42,.42,1],"fill":[0,0,0,0],"width":2,"generalize":False,"scene3d":{"role":"ground","source_detail":True,"material":{"kind":"asphalt"},"road_appearance":{"illustrative_vehicles_per_km":5}}}
write(out/"config.json",{"renderer":"cpu","view":{"lon":0,"lat":43,"zoom":15},"layers":[{"id":"roads","title":"Synthetic roads","kind":"geojson","path":"roads.geojson","visible":True,"style":style}]})
subprocess.run(["gdal_create","-q","-of","GTiff","-ot","Float32","-outsize","128","128","-burn","100","-a_srs","EPSG:4326","-a_ullr","-.05","43.05",".05","42.95",str(out/"dem.tif")],check=True)
write(out/"dem-registry.json",[{"id":"fixture","title":"Synthetic DTM","path":"dem.tif","target_epsg":32631,"units":"metres","surface_kind":"dtm"}])
with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
env.update(MAP_CONFIG=str(out/"config.json"),MAP_DEM_CONFIG=str(out/"dem-registry.json"),MAP_RENDERER="cpu",MAP_OBLIQUE_BACKEND="cpu",MAP_BIND=f"127.0.0.1:{port}",MAP_PROJECTS_DIR=str(out/"projects"),MAP_AI_ENABLE="0",MAP_LOG_LEVEL="debug",MAP_LOG_FORMAT="json",MAP_DISK_TILE_CACHE_MODE="off",MAP_REQUIRE_HARDWARE_GPU="0",MAP_BLENDER_ENABLE="1",MAP_BLENDER_DEVICE="cpu",MAP_BLENDER_EXECUTABLE=str(blender),MAP_BLENDER_TIMEOUT_SECS="180",TMPDIR=str(out))
base=f"http://127.0.0.1:{port}"
z=15;step=2*20037508.342789244/(256*2**z);bbox=[-300*step,north-240*step,320*step,north+260*step];dims=[620,500]
params={"dem":"registry:fixture","renderer":"cycles","blender_samples":8,"sensor":"none","lighting":"day","tilt":0,"azimuth":135,"layers":"roads","viewport_bbox":",".join(map(str,bbox)),"viewport_width":dims[0],"viewport_height":dims[1]}
url=base+f"/viewport3d/{z}?"+urlencode(params)
results={}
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
        # Confirm actual raw glTF material and texture; select tile covering
        # eastern half of the same synthetic full-road source.
        n=2**z
        x=n//2
        y=int((1-math.asinh(math.tan(math.radians(43.)))/math.pi)/2*n)
        with urlopen(base+f"/scene3d/{z}/{x}/{y}/model.glb?dem=registry:fixture&layers=roads",timeout=180) as r:
            glb=r.read()
        assert glb[:4]==b"glTF"
        body=json.loads(glb[20:20+struct.unpack("<I",glb[12:16])[0]])
        sources=[m.get("extras",{}).get("source","") for m in body["materials"]]
        results["material_sources"]=sources
        results["glb_bytes"]=len(glb)
        (out/"road.glb").write_bytes(glb)
        start=time.monotonic()
        with urlopen(url,timeout=240) as r:
            raw=r.read();headers={k.lower():v for k,v in r.headers.items()}
        assert struct.unpack(">II",raw[16:24])==tuple(dims)
        assert headers["x-map-3d-device"]=="cpu"
        results.update(seconds=time.monotonic()-start,headers=headers)
        (out/"frame.png").write_bytes(raw)
        img=Image.open(out/"frame.png").convert("RGB")
        rows=[]
        for road in roads:
            py=round((bbox[3]-north-road["y"])/(bbox[3]-bbox[1])*dims[1])
            patch=img.crop((60,py-2,560,py+3))
            rgb=ImageStat.Stat(patch).mean
            red=sum(r>g*1.35 and r>b*1.35 for r,g,b in patch.getdata())
            rows.append({"kind":road["highway"],"row":py,"mean_rgb":rgb,"red_pixels":red})
        results["road_rows"]=rows
    finally:
        proc.terminate();proc.wait(timeout=15)
records=[]
for line in (out/"server.log").read_text().splitlines():
    try:fields=json.loads(line).get("fields",{})
    except ValueError:continue
    if fields.get("message")=="Blender source mesh exported":records.append(fields)
results["projected_exports"]=records
write(out/"metrics.json",results)
assert records and records[-1]["asset_instances"]>=0
if expect_new:
    assert any("aerial_asphalt" in s for s in sources),sources
    assert records[-1]["asset_instances"]>6,records
print(json.dumps(results,indent=2))
