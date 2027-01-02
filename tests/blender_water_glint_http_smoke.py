"""Actual local projected Blender Cycles water glint/wave HTTP regression.
Usage: python3 tests/blender_water_glint_http_smoke.py BIN OUT [BLENDER]
CPU, no denoiser, no network/DEM required.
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
from PIL import Image,ImageChops,ImageStat,ImageFilter

binary,out=(Path(p).resolve() for p in sys.argv[1:3])
blender=Path(sys.argv[3] if len(sys.argv)>3 else "/usr/bin/blender").resolve()
out.mkdir(parents=True,exist_ok=True)
W=2*20037508.342789244
span=2*W/2**19

def write(name,value):
    (out/name).write_text(json.dumps(value),encoding="utf-8")

def lonlat(x,y):
    return [math.degrees(x/6378137),math.degrees(math.atan(math.sinh(y/6378137)))]

def box(a,b,c,d,props):
    ring=[lonlat(x,y) for x,y in [(a,b),(c,b),(c,d),(a,d),(a,b)]]
    return {"type":"FeatureCollection","features":[{"type":"Feature","properties":props,"geometry":{"type":"Polygon","coordinates":[ring]}}]}

write("base.geojson",box(-span,-2*span,2*span,span,{}))
write("water.geojson",box(.36*span,-2*span,2*span,span,{"natural":"water"}))
overview_span=W/2**14
write("offshore.geojson",box(-overview_span,-2*overview_span,2*overview_span,overview_span,{"natural":"water"}))

def layer(name,src,color,kind,normal):
    mat={"kind":kind,"roughness":.16 if kind=="water" else .85,"normal_strength":normal}
    if kind=="water":
        mat["water_shelf_m"]=0
    return {"id":name,"title":name,"kind":"geojson","path":src+".geojson","visible":True,
            "style":{"fill":[*color,1],"generalize":False,"scene3d":{"role":"ground","source_detail":True,"material":mat}}}

write("config.json",{"renderer":"cpu","layers":[layer("base","base",[.55,.47,.35],"neutral",0),
      layer("calm","water",[.12,.33,.50],"water",0),layer("waves","water",[.12,.33,.50],"water",.32),
      layer("offshore","offshore",[.12,.33,.50],"water",.32)]})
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
        for label,z,world,size,ids,sun in [
            ("calm",19,span,512,"base,calm",100),
            ("waves",19,span,512,"base,waves",100),
            ("no-sun",19,span,512,"base,waves",0),
            ("overview",14,overview_span,256,"offshore",100),
        ]:
            params={"renderer":"cycles","dem":"off","blender_samples":12,"blender_denoise":"false","blender_device":"cpu",
                    "sensor":"none","lighting":"day","tilt":0,"azimuth":135,"sun_azimuth":90,"sun_elevation":78,"sun_strength":sun,
                    "layers":ids,"viewport_bbox":",".join(map(str,[0,-world,world,0])),"viewport_width":size,"viewport_height":size}
            url=base+f"/viewport3d/{z}?"+urlencode(params)
            with urlopen(url,timeout=240) as r:
                assert r.status==200 and r.headers["x-map-3d-device"]=="cpu",dict(r.headers)
                raw=r.read();(out/(label+".png")).write_bytes(raw)
                headers[label]=dict(r.headers)
            if label=="waves":
                with urlopen(url,timeout=240) as r:
                    assert r.headers["x-map-3d-cache"]=="hit" and raw==r.read()
    finally:
        proc.terminate();proc.wait(timeout=15)

imgs={n:Image.open(out/(n+".png")).convert("RGB") for n in ("calm","waves","no-sun")}
land=(10,20,90,480);sea=(250,20,480,480)
land_delta=ImageStat.Stat(ImageChops.difference(imgs["calm"],imgs["waves"]).crop(land)).mean
def stats(im):
    x=im.crop(sea).convert("L")
    high=ImageChops.difference(x,x.filter(ImageFilter.GaussianBlur(radius=2)))
    return {"luma":ImageStat.Stat(x).mean[0],"detail":ImageStat.Stat(high).mean[0],"std":ImageStat.Stat(x).stddev[0]}
metrics={k:stats(im) for k,im in imgs.items()}
assert sum(land_delta)<1,land_delta
assert metrics["waves"]["std"]>metrics["calm"]["std"]+1,metrics
assert metrics["waves"]["detail"]>metrics["calm"]["detail"]+.3,metrics
assert metrics["waves"]["luma"]>metrics["no-sun"]["luma"]+4,metrics
crop=Image.open(out/"overview.png").convert("L").crop((32,32,224,224))
values=list(crop.getdata());mean=sum(values)/len(values);mpp=overview_span/256
amps=[]
for period,angle in [(132.,.27),(437.,1.76)]:
    c=s=0.
    for i,value in enumerate(values):
        y,x=divmod(i,crop.width);phase=math.tau*mpp*(x*math.cos(angle)-y*math.sin(angle))/period
        c+=(value-mean)*math.cos(phase);s+=(value-mean)*math.sin(phase)
    amps.append(2*math.hypot(c,s)/len(values))
assert max(amps)<2.5,amps
metrics["land_mean_abs_delta"]=land_delta
metrics["former_periodic_stripe_amplitudes_dn"]=amps
write("metrics.json",{"pixels":metrics,"headers":headers})
print(json.dumps(metrics,indent=2))
