"""Actual projected Blender CPU HTTP global Water profile test.
Usage: python3 tests/blender_global_water_styles_http_smoke.py BIN OUT [BLENDER]
No network, GPU or measured DEM required.
"""
import json, math, os, socket, subprocess, sys, time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen
from urllib.error import HTTPError
from PIL import Image,ImageChops,ImageStat,ImageFilter

binary,out=(Path(p).resolve() for p in sys.argv[1:3])
blender=Path(sys.argv[3] if len(sys.argv)>3 else "/usr/bin/blender").resolve()
out.mkdir(parents=True,exist_ok=True)
W=2*20037508.342789244
span=2*W/2**19
overview=W/2**15

def write(name,value):
    (out/name).write_text(json.dumps(value),encoding="utf-8")
def lonlat(x,y):
    return [math.degrees(x/6378137),math.degrees(math.atan(math.sinh(y/6378137)))]
def box(a,b,c,d,props):
    ring=[lonlat(x,y) for x,y in [(a,b),(c,b),(c,d),(a,d),(a,b)]]
    return {"type":"FeatureCollection","features":[{"type":"Feature","properties":props,"geometry":{"type":"Polygon","coordinates":[ring]}}]}
def layer(name,src,color,kind):
    mat={"kind":kind,"roughness":.16 if kind=="water" else .85,"normal_strength":.32 if kind=="water" else 0}
    if kind=="water":mat["water_shelf_m"]=0
    return {"id":name,"title":name,"kind":"geojson","path":src+".geojson","visible":True,
            "style":{"fill":[*color,1],"generalize":False,"scene3d":{"role":"ground","source_detail":True,"material":mat}}}

write("base.geojson",box(-overview*2,-overview*3,overview*3,overview*2,{}))
write("water.geojson",box(.36*span,-overview*3,overview*3,overview*2,{"natural":"water"}))
write("coast.geojson",box(.36*overview,-overview*3,overview*3,overview*2,{"natural":"water"}))
write("config.json",{"renderer":"cpu","layers":[layer("base","base",[.55,.47,.35],"neutral"),
      layer("water","water",[.12,.33,.50],"water"),layer("coast","coast",[.12,.33,.50],"water")]})
with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
env.update(MAP_CONFIG=str(out/"config.json"),MAP_RENDERER="cpu",MAP_OBLIQUE_BACKEND="cpu",
           MAP_BIND=f"127.0.0.1:{port}",MAP_PROJECTS_DIR=str(out/"projects"),MAP_AI_ENABLE="0",MAP_LOG_LEVEL="debug",
           MAP_LOG_FORMAT="json",MAP_DISK_TILE_CACHE_MODE="off",MAP_REQUIRE_HARDWARE_GPU="0",MAP_BLENDER_ENABLE="1",
           MAP_BLENDER_DEVICE="cpu",MAP_BLENDER_EXECUTABLE=str(blender),MAP_BLENDER_TIMEOUT_SECS="180",TMPDIR=str(out))
base=f"http://127.0.0.1:{port}";headers={}
common={"renderer":"cycles","dem":"off","blender_samples":12,"blender_denoise":"false","blender_device":"cpu",
        "sensor":"none","lighting":"day","tilt":0,"azimuth":135,"sun_azimuth":90,"sun_elevation":78,"sun_strength":100}
viewport={**common,"layers":"base,water","viewport_bbox":",".join(map(str,[0,-span,span,0])),"viewport_width":512,"viewport_height":512}
route="/viewport3d/19"
coast={**common,"layers":"base,coast","viewport_bbox":",".join(map(str,[0,-overview,overview,0])),"viewport_width":256,"viewport_height":256}

def fetch(label,path,params,style,cache=None,expected=None):
    url=base+path+"?"+urlencode(params)
    with urlopen(url,timeout=240) as r:
        assert r.status==200 and r.headers["x-map-3d-device"]=="cpu",dict(r.headers)
        assert r.headers["x-map-3d-water-style"]==style,dict(r.headers)
        if cache is not None:assert r.headers["x-map-3d-cache"]==cache,dict(r.headers)
        raw=r.read()
        if expected is not None:assert raw==expected
        (out/(label+".png")).write_bytes(raw);headers[label]=dict(r.headers)
        return raw
def bad_request(path,params):
    try:
        with urlopen(base+path+"?"+urlencode(params),timeout=10) as r:raise AssertionError(dict(r.headers))
    except HTTPError as e:assert e.code==400,(e.code,e.read())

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
        # No override and explicit source preserve the exact saved materials.
        src=fetch("source",route,viewport,"source")
        fetch("source-explicit",route,{**viewport,"water_style":"source"},"source","hit",src)
        calm=fetch("calm",route,{**viewport,"water_style":"calm"},"calm")
        wind=fetch("wind",route,{**viewport,"water_style":"wind"},"wind")
        assert calm!=wind
        fetch("wind-repeat",route,{**viewport,"water_style":"wind"},"wind","hit",wind)
        # Custom coefficients exactly equivalent to calm share the same GLB
        # and render cache, but retain the correct API response style header.
        fetch("calm-custom",route,{**viewport,"water_style":"custom","water_roughness":8,
              "water_waves":0,"water_shelf_m":520,"water_shallow_mix":100},"custom","hit",calm)
        fetch("coastal","/viewport3d/15",{**coast,"water_style":"coastal"},"coastal")
        fetch("offshore","/viewport3d/15",{**coast,"water_style":"offshore"},"offshore")
        # Ordinary 3D XYZ tile uses the very same override logic.
        tile={**common,"layers":"base,water","water_style":"wind"}
        fetch("xyz-wind","/tiles3d/19/262144/262144.png",tile,"wind")
        for extra in [{"water_style":"bad"},{"water_style":"custom","water_waves":20},{"water_style":"wind","water_waves":20},
                      {"water_style":"custom","water_roughness":101,"water_waves":20,"water_shelf_m":0,"water_shallow_mix":0},
                      {"water_waves":20}]:
            bad_request(route,{**viewport,**extra})
        bad_request("/tiles3d/19/262144/262144.png",{**tile,"renderer":"raster"})
        bad_request("/scene3d/19/262144/262144/model.glb",{"layers":"base,water","water_style":"wind"})
    finally:
        proc.terminate();proc.wait(timeout=15)

imgs={n:Image.open(out/(n+".png")).convert("RGB") for n in ("calm","wind","coastal","offshore")}
land=(10,20,90,480);sea=(250,20,480,480)
land_delta=ImageStat.Stat(ImageChops.difference(imgs["calm"],imgs["wind"]).crop(land)).mean
def stats(im):
    x=im.crop(sea).convert("L")
    high=ImageChops.difference(x,x.filter(ImageFilter.GaussianBlur(radius=2)))
    return {"luma":ImageStat.Stat(x).mean[0],"detail":ImageStat.Stat(high).mean[0],"std":ImageStat.Stat(x).stddev[0]}
metrics={k:stats(imgs[k]) for k in ("calm","wind")}
assert sum(land_delta)<1,land_delta
assert metrics["wind"]["std"]>metrics["calm"]["std"]+.8,metrics
shore=(96,24,112,230)
coastal=ImageStat.Stat(imgs["coastal"].crop(shore)).mean
offshore=ImageStat.Stat(imgs["offshore"].crop(shore)).mean
assert coastal[1]/max(1,coastal[2])>offshore[1]/max(1,offshore[2])+.02,(coastal,offshore)
metrics["land_mean_abs_delta"]=land_delta
metrics["shore_rgb"]={"coastal":coastal,"offshore":offshore}
write("metrics.json",{"pixels":metrics,"headers":headers})
print(json.dumps(metrics,indent=2))
