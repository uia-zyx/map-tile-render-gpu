"""Actual projected Blender CPU material regression; no network or private data.

Usage: python3 tests/blender_ground_material_http_smoke.py BIN OUT [BLENDER]
Requires gdal_create, Blender 4.3 and Pillow. No denoiser/GPU required.
"""
import json
import math
import os
import socket
import subprocess
import sys
import time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen
from PIL import Image, ImageChops, ImageFilter, ImageStat

binary, out = (Path(p).resolve() for p in sys.argv[1:3])
blender = Path(sys.argv[3] if len(sys.argv)>3 else "/usr/bin/blender").resolve()
out.mkdir(parents=True, exist_ok=True)

def write(name,value):
    (out/name).write_text(json.dumps(value),encoding="utf-8")

def lonlat(x,y):
    return [math.degrees(x/6378137),math.degrees(math.atan(math.sinh(y/6378137)))]

def box(a,b,c,d,props,holes=()):
    r=[lonlat(x,y) for x,y in [(a,b),(c,b),(c,d),(a,d),(a,b)]]
    return {"type":"Feature","properties":props,"geometry":{"type":"Polygon","coordinates":[r]+[[lonlat(x,y) for x,y in h]for h in holes]}}

# A real 4x4 z15 native footprint, not an image pasted into Blender. Four
# source-classified materials, one forest hole with water and one building.
span=8*20037508.342789244/(2**15)
bbox=[0,-span,span,0]
layers=[]
def layer(name,color,features,scene=None):
    write(name+".geojson",{"type":"FeatureCollection","features":features})
    style3d={"role":"ground","source_detail":True}
    if scene:style3d.update(scene)
    layers.append({"id":name,"title":name,"kind":"geojson","path":name+".geojson","visible":True,
                   "style":{"fill":[*color,1],"generalize":False,"scene3d":style3d}})

h=span/2
layer("base",[.58,.55,.44],[box(*bbox,{"name":"White cartographic background (not geographic data)"})])
layer("forest",[.24,.42,.25],[box(100,-h+50,h-50,-100,{"natural":"wood"},
                                  [[(800,-1450),(800,-1050),(1200,-1050),(1200,-1450),(800,-1450)]])],
      {"assets":{"asset":"forest_mix","placement":"scatter","spacing_m":7,"height_m":8,"min_zoom":18,"detail_zoom":20}})
layer("grass",[.43,.57,.30],[box(h+50,-h+50,span-100,-100,{"natural":"grassland"})])
layer("field",[.58,.48,.32],[box(100,-span+100,h-50,-h-50,{"landuse":"farmland"})])
layer("sand",[.66,.61,.47],[box(h+50,-span+100,span-100,-h-50,{"natural":"sand"})])
layer("water",[.12,.33,.50],[box(800,-1450,1200,-1050,{"natural":"water"})])
layer("building",[.66,.17,.12],[box(h-180,-h-180,h+180,-h+180,{"building":"yes","height":12})],{"role":"building","fixed_height_m":12})
write("config.json",{"renderer":"cpu","layers":layers,"view":{"lon":.02,"lat":-.02,"zoom":15}})
subprocess.run(["gdal_create","-q","-of","GTiff","-ot","Float32","-outsize","128","128","-burn","100",
                "-a_srs","EPSG:4326","-a_ullr","-.05",".05",".1","-.1",str(out/"dem.tif")],check=True)
write("dem-registry.json",[{"id":"fixture","title":"Synthetic DTM","path":"dem.tif","target_epsg":32631,"units":"metres","surface_kind":"dtm"}])
with socket.socket() as sock:
    sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
env.update(MAP_CONFIG=str(out/"config.json"),MAP_DEM_CONFIG=str(out/"dem-registry.json"),MAP_RENDERER="cpu",MAP_OBLIQUE_BACKEND="cpu",
           MAP_BIND=f"127.0.0.1:{port}",MAP_PROJECTS_DIR=str(out/"projects"),MAP_AI_ENABLE="0",MAP_LOG_LEVEL="debug",
           MAP_LOG_FORMAT="json",MAP_DISK_TILE_CACHE_MODE="off",MAP_REQUIRE_HARDWARE_GPU="0",MAP_BLENDER_ENABLE="1",
           MAP_BLENDER_DEVICE="cpu",MAP_BLENDER_EXECUTABLE=str(blender),MAP_BLENDER_TIMEOUT_SECS="180",TMPDIR=str(out))
base=f"http://127.0.0.1:{port}"
with (out/"server.log").open("wb") as log:
    proc=subprocess.Popen([str(binary)],cwd=out,env=env,stdout=log,stderr=subprocess.STDOUT)
    try:
        for i in range(500):
            assert proc.poll() is None
            try:
                with urlopen(base+"/healthz",timeout=1) as r:
                    if json.load(r)["status"]=="ok":break
            except OSError:pass
            time.sleep(.1)
        else:raise AssertionError("renderer not ready")
        params={"dem":"registry:fixture","renderer":"cycles","blender_samples":4,"sensor":"none","lighting":"day","tilt":0,
                "azimuth":135,"layers":",".join(l["id"] for l in layers),"viewport_bbox":",".join(map(str,bbox)),
                "viewport_width":1024,"viewport_height":1024}
        url=base+"/viewport3d/15?"+urlencode(params)
        with urlopen(url,timeout=240) as r:
            assert r.status==200 and r.headers["x-map-3d-device"]=="cpu",dict(r.headers)
            assert int(r.headers["x-map-3d-source-faces"])>0
            raw=r.read();(out/"ground.png").write_bytes(raw)
            headers=dict(r.headers)
        with urlopen(url,timeout=240) as r:
            assert r.headers["x-map-3d-cache"]=="hit" and r.read()==raw
        # Same footprint at z12 (eightfold ground pixel size), only the
        # explicitly unclassified backdrop. No painted faux weather or
        # rescaled high-amplitude microtexture at regional scale.
        distant=dict(params,layers="base",viewport_width=128,viewport_height=128,blender_samples=8)
        with urlopen(base+"/viewport3d/12?"+urlencode(distant),timeout=240) as r:
            assert r.status==200 and r.headers["x-map-3d-device"]=="cpu"
            (out/"backdrop-z12.png").write_bytes(r.read())
    finally:
        proc.terminate();proc.wait(timeout=15)

records=[];optics=[]
for line in (out/"server.log").read_text().splitlines():
    try:fields=json.loads(line).get("fields",{})
    except ValueError:continue
    if fields.get("message")=="blender_worker_complete":records.append(fields)
    if fields.get("message")=="blender_ground_optics":optics.append(fields)
# Verify actual worker metadata, not just a source constant or unit test.
assert len(records)==2 and records[0]["classified_ground_materials"]>=4,records
assert len(optics)==2 and optics[0]["raw_vertex_paint_materials"]==records[0]["classified_ground_materials"],optics
assert optics[1]["tile_z"]==12 and optics[1]["raw_vertex_paint_materials"]==1,optics
assert optics[1]["backdrop_contrast_fraction"]<=.09,optics
small=Image.open(out/"backdrop-z12.png").convert("L");assert small.size==(128,128)
# Exclude edges where source geometry ends; measure spatial variation after
# suppressing stochastic Cycles sampling noise.
patch=small.crop((16,16,112,112)).filter(ImageFilter.GaussianBlur(radius=1.5))
backdrop_stddev=ImageStat.Stat(patch).stddev[0]
assert backdrop_stddev<8,backdrop_stddev
image=Image.open(out/"ground.png").convert("RGB")
assert image.size==(1024,1024)
# Open-water forest hole and building remain the original physical geometry.
r,g,b=image.getpixel((209,262))
assert b>g>r,(r,g,b)
r,g,b=image.getpixel((512,512))
assert r>g*1.35 and r>b*1.35,(r,g,b)
boxes={"forest":(50,50,450,180),"grass":(570,60,960,450),"field":(50,570,450,960),"sand":(570,570,960,960)}
metrics={}
for name,rect in boxes.items():
    patch=image.crop(rect).convert("L")
    highpass=ImageChops.difference(patch,patch.filter(ImageFilter.GaussianBlur(radius=2)))
    metrics[name]={"mean":ImageStat.Stat(patch).mean[0],"detail":ImageStat.Stat(highpass).mean[0]}
    assert metrics[name]["detail"]>3,metrics
write("metrics.json",{"headers":headers,"worker":records[0],"ground_optics":optics,"distant_backdrop_stddev":backdrop_stddev,"materials":metrics})
print(json.dumps(metrics,indent=2))
