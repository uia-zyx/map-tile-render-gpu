"""Actual CPU Cycles climate regression on a local projected scene.

Usage: python3 tests/blender_volume_http_smoke.py BIN OUT [BLENDER]
Requires gdal_create, Blender 4.3+, Pillow. No network or physical GPU.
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
from PIL import Image, ImageChops, ImageStat

binary, out = (Path(p).resolve() for p in sys.argv[1:3])
blender = Path(sys.argv[3] if len(sys.argv)>3 else "/usr/bin/blender").resolve()
out.mkdir(parents=True, exist_ok=True)

def write(name, value):
    (out/name).write_text(json.dumps(value), encoding="utf-8")

def lonlat(x, y):
    return [math.degrees(x/6378137), math.degrees(math.atan(math.sinh(y/6378137)))]

def box(a, b, c, d, props):
    points = [lonlat(x,y) for x,y in [(a,b),(c,b),(c,d),(a,d),(a,b)]]
    return {"type":"Feature","properties":props,"geometry":{"type":"Polygon","coordinates":[points]}}

z = 12
span = 2*20037508.342789244/(2**z)
middle = span/2
layers = []
def layer(name, color, features, options=None):
    write(name+".geojson", {"type":"FeatureCollection","features":features})
    style3d = {"role":"ground","source_detail":True}
    if options:
        style3d.update(options)
    layers.append({"id":name,"title":name,"kind":"geojson","path":name+".geojson",
                   "visible":True, "style":{"fill":[*color,1],"generalize":False,"scene3d":style3d}})
layer("base", [.34,.40,.25], [box(-span,-2*span,2*span,span,{})])
layer("dark", [.12,.21,.08], [box(0,-middle,middle,0,{}),box(middle,-span,span,-middle,{})])
layer("light", [.85,.82,.67], [box(middle,-middle,span,0,{}),box(0,-span,middle,-middle,{})])
layer("building", [.70,.14,.12], [box(middle-180,-middle-180,middle+180,-middle+180,{"building":"yes","height":32})],
      {"role":"building","fixed_height_m":32})
write("config.json", {"renderer":"cpu","layers":layers})
subprocess.run(["gdal_create","-q","-of","GTiff","-ot","Float32","-outsize","128","128","-burn","100",
                "-a_srs","EPSG:4326","-a_ullr","-.2",".2",".2","-.2",str(out/"dem.tif")], check=True)
write("dem-registry.json",[{"id":"fixture","title":"Synthetic DTM","path":"dem.tif","target_epsg":32631,
                            "units":"metres","surface_kind":"dtm"}])
with socket.socket() as sock:
    sock.bind(("127.0.0.1",0)); port=sock.getsockname()[1]
env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
env.update(MAP_CONFIG=str(out/"config.json"),MAP_DEM_CONFIG=str(out/"dem-registry.json"),MAP_RENDERER="cpu",
           MAP_OBLIQUE_BACKEND="cpu", MAP_BIND=f"127.0.0.1:{port}", MAP_PROJECTS_DIR=str(out/"projects"),
           MAP_AI_ENABLE="0",MAP_LOG_LEVEL="debug",MAP_LOG_FORMAT="json",MAP_DISK_TILE_CACHE_MODE="off",
           MAP_REQUIRE_HARDWARE_GPU="0",MAP_BLENDER_ENABLE="1",MAP_BLENDER_DEVICE="cpu",
           MAP_BLENDER_EXECUTABLE=str(blender),MAP_BLENDER_TIMEOUT_SECS="180",TMPDIR=str(out))
base=f"http://127.0.0.1:{port}"
headers, images = {}, {}
common = {"dem":"registry:fixture","renderer":"cycles","blender_samples":32,"blender_denoise":"false",
          "sensor":"none","lighting":"day","tilt":0,"azimuth":135,"layers":",".join(l["id"] for l in layers),
          "cloud_type":"cumulus","weather_seed":123,"weather_intensity":100}
def get(name, **settings):
    params=dict(common,**settings)
    url=base+f"/tiles3d/{z}/{2**(z-1)}/{2**(z-1)}.png?"+urlencode(params)
    with urlopen(url, timeout=240) as r:
        assert r.status==200 and r.headers["x-map-3d-device"]=="cpu",dict(r.headers)
        headers[name]=dict(r.headers); images[name]=r.read();(out/(name+".png")).write_bytes(images[name])
        expect_volume=params.get("weather","clear")!="clear" and params["weather_intensity"]!=0
        assert r.headers["x-map-3d-atmosphere"]==("blender-participating-media-synthetic" if expect_volume else "clear")
        assert int(r.headers["x-map-3d-source-faces"])>0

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
        else: raise AssertionError("renderer not ready")
        get("clear",weather="clear")
        get("zero-cloud",weather="cloudy",weather_intensity=0)
        get("fog",weather="fog")
        get("cloud",weather="cloudy")
        get("cloud-repeat",weather="cloudy")
        get("cloud-other-seed",weather="cloudy",weather_seed=124)
        # Sensor processing must still occur after physical weather.
        get("fog-mono",weather="fog",sensor="mono",blur=2,noise=0)
    finally:
        proc.terminate();proc.wait(timeout=15)

# Source footprint, geometry and camera don't change just because weather
# changes. Cache hashes retain exact weather seed/profile/intensity.
assert len({h["x-map-3d-source-faces"] for n,h in headers.items() if n!="fog-mono"})==1,headers
assert images["cloud"]==images["cloud-repeat"] and headers["cloud-repeat"]["x-map-3d-cache"]=="hit"
assert images["clear"]==images["zero-cloud"]
def pic(name):
    im=Image.open(out/(name+".png")).convert("RGB")
    assert im.size==(256,256)
    return im
clear,fog,cloud,other,mono=map(pic,["clear","fog","cloud","cloud-other-seed","fog-mono"])
contrast=lambda im: ImageStat.Stat(im.convert("L")).stddev[0]
difference=lambda a,b: sum(ImageStat.Stat(ImageChops.difference(a,b)).mean)/3
metrics={"clear_contrast":contrast(clear),"fog_contrast":contrast(fog),
         "cloud_delta":difference(clear,cloud),"seed_delta":difference(cloud,other)}
assert metrics["fog_contrast"] < metrics["clear_contrast"]*.85, metrics
assert metrics["cloud_delta"]>2 and metrics["seed_delta"]>1.,metrics
assert all(r==g==b for r,g,b in mono.getdata())
records=[]
for line in (out/"server.log").read_text().splitlines():
    try: fields=json.loads(line).get("fields",{})
    except ValueError: continue
    if fields.get("message")=="blender_worker_complete": records.append(fields)
assert sum(f.get("weather_volume_objects")==1 and f.get("weather_mode")=="blender-participating-media-synthetic" for f in records)==2,records
assert sum(f.get("weather_volume_objects")==2 and f.get("weather_mode")=="blender-participating-media-synthetic" for f in records)==2,records
assert sum(f.get("fog_grounding")=="source_dem_facets" for f in records)==4,records
assert sum(f.get("weather_volume_objects")==0 for f in records)==2,records
write("metrics.json",{"headers":headers,"pixels":metrics,"worker":records})
print(json.dumps(metrics,indent=2))
