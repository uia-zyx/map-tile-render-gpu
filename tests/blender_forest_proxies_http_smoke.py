"""Actual projected HTTP Blender forest/proxy regression, CPU/no denoiser.
Usage: python3 tests/blender_forest_proxies_http_smoke.py BIN OUT [BLENDER]
"""
import json
import math
import os
from pathlib import Path
import socket
import subprocess
import sys
import time
from urllib.parse import urlencode
from urllib.request import urlopen
from PIL import Image, ImageStat

binary,out=(Path(p).resolve() for p in sys.argv[1:3])
blender=Path(sys.argv[3] if len(sys.argv)>3 else "/usr/bin/blender").resolve()
out.mkdir(parents=True,exist_ok=True)
W=2*20037508.342789244

def write(name,value):
    (out/name).write_text(json.dumps(value),encoding="utf-8")

def lonlat(x,y):
    return [math.degrees(x/6378137),math.degrees(math.atan(math.sinh(y/6378137)))]

def ring(a,b,c,d):
    return [lonlat(x,y) for x,y in [(a,b),(c,b),(c,d),(a,d),(a,b)]]

def box(a,b,c,d,props,holes=()):
    return {"type":"Feature","properties":props,"geometry":{"type":"Polygon","coordinates":[ring(a,b,c,d)]+list(holes)}}

layers=[]
def layer(name,color,features,scene=None):
    write(name+".geojson",{"type":"FeatureCollection","features":features})
    style3d={"role":"ground","source_detail":True}
    if scene:style3d.update(scene)
    layers.append({"id":name,"title":name,"kind":"geojson","path":name+".geojson","visible":True,
                   "style":{"fill":[*color,1],"generalize":False,"scene3d":style3d}})

# One and the same woodland lies inside both the actual z10 tile (39km)
# and 4x4 z15 square. The explicit old scatter minzoom is intentionally
# above z15: the projected physical path must not use that budget fallback.
span15=4*W/2**15
span10=W/2**10
forest=(400,-2800,2800,-400)
hole=(1200,-1800,1800,-1200)
layer("base",[.60,.55,.44],[box(0,-span10,span10,0,{})])
layer("forest",[.20,.36,.19],[box(*forest,{"natural":"wood"},[ring(*hole)])],
      {"assets":{"asset":"forest_mix","placement":"scatter","spacing_m":7,"height_m":8,"min_zoom":18,"detail_zoom":20}})
# Separate explicitly tagged source layer without AssetPlacement: overlapping
# wood must be deduplicated and the isolated 350m stand must also be included.
layer("wood-extra",[.20,.36,.19],[box(400,-2800,1100,-400,{"natural":"wood"}),
                                  box(3000,-900,3350,-550,{"landuse":"forest"})])
layer("water",[.12,.33,.50],[box(*hole,{"natural":"water"})],{"material":{"kind":"water"}})
layer("roof",[.72,.18,.12],[box(700,-800,900,-600,{"building":"yes","height":20})],{"role":"building","fixed_height_m":20})
write("config.json",{"renderer":"cpu","layers":layers,"view":{"lon":.02,"lat":-.02,"zoom":15}})
with socket.socket() as sock:
    sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
env.update(MAP_CONFIG=str(out/"config.json"),MAP_RENDERER="cpu",MAP_OBLIQUE_BACKEND="cpu",
           MAP_BIND=f"127.0.0.1:{port}",MAP_PROJECTS_DIR=str(out/"projects"),MAP_AI_ENABLE="0",MAP_LOG_LEVEL="debug",
           MAP_LOG_FORMAT="json",MAP_DISK_TILE_CACHE_MODE="off",MAP_REQUIRE_HARDWARE_GPU="0",MAP_BLENDER_ENABLE="1",
           MAP_BLENDER_DEVICE="cpu",MAP_BLENDER_EXECUTABLE=str(blender),MAP_BLENDER_TIMEOUT_SECS="180",TMPDIR=str(out))
base=f"http://127.0.0.1:{port}"
headers={}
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
        for z,span,size in [(10,span10,256),(15,span15,1024)]:
            params={"renderer":"cycles","blender_samples":2,"blender_denoise":"false","blender_device":"cpu","sensor":"none",
                    "lighting":"day","tilt":0,"azimuth":135,"layers":",".join(l["id"] for l in layers),
                    "viewport_bbox":",".join(map(str,[0,-span,span,0])),"viewport_width":size,"viewport_height":size}
            url=base+f"/viewport3d/{z}?"+urlencode(params)
            with urlopen(url,timeout=240) as r:
                assert r.status==200 and r.headers["x-map-3d-device"]=="cpu",dict(r.headers)
                assert int(r.headers["x-map-3d-source-faces"])>0
                raw=r.read();(out/f"z{z}.png").write_bytes(raw)
                headers[str(z)]=dict(r.headers)
            with urlopen(url,timeout=240) as r:
                assert r.headers["x-map-3d-cache"]=="hit" and r.read()==raw
    finally:
        proc.terminate();proc.wait(timeout=15)

records=[]
for line in (out/"server.log").read_text().splitlines():
    try:fields=json.loads(line).get("fields",{})
    except ValueError:continue
    if fields.get("message")=="blender_worker_complete":records.append(fields)
# One source placement per 7m projected lattice cell: duplicates and hole
# excluded. Raw source triangles are finite, not one copy of each tree.
assert len(records)==2,records
assert records[0]["physical_forest_instances"]==records[1]["physical_forest_instances"],records
count=records[0]["physical_forest_instances"]
assert all(r["forest_shared_meshes"]==3 and r["forest_shared_model_faces"]==388 and r["forest_unshared_equivalent_faces"]>1000*r["forest_shared_model_faces"] and r["forest_conflicting_roots"]>0 for r in records),records
assert 111000<count<113500,records
assert all(r["source_faces"]<100000 for r in records),records
image=Image.open(out/"z15.png").convert("RGB")
assert image.size==(1024,1024)
def sample(x,y):
    px=int(x/span15*1024);py=int(-y/span15*1024)
    return ImageStat.Stat(image.crop((px-3,py-3,px+4,py+4))).mean
r,g,b=sample(1500,-1500)
assert b>g>r,(r,g,b)
r,g,b=sample(800,-700)
assert r>g*1.3 and r>b*1.3,(r,g,b)
r,g,b=sample(550,-2400)
assert g>r*1.1 and g>b*1.1,(r,g,b)
write("metrics.json",{"headers":headers,"worker":records,"physical_instances":count})
print(json.dumps({"physical_instances":count,"native_faces":[r["source_faces"] for r in records],"zoom":[10,15]}))
