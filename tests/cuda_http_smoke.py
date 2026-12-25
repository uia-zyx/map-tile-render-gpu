#!/usr/bin/env python3
"""Run only on the real CUDA service with default root demo data; no mock GPU."""
import io,json,math,sys,time,urllib.request,urllib.parse
from PIL import Image
base=sys.argv[1].rstrip("/")
def get(path):
    t=time.perf_counter()
    with urllib.request.urlopen(base+path,timeout=120) as r:
        return r.read(),time.perf_counter()-t
health=json.loads(get("/healthz")[0])
assert health["backend"]=="cuda" and health["hardware_confirmed"] is True and not health["software"],health
lon,lat,z=37.6,55.75,14
x=int((lon+180)/360*2**z);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*2**z)
R=20037508.342789244;cx=lon/180*R;cy=R*math.asinh(math.tan(math.radians(lat)))/math.pi
q=urllib.parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX=f"{cx-1600},{cy-1600},{cx+1600},{cy+1600}",WIDTH=384,HEIGHT=384,LAYERS="forest,water,roads,buildings",STYLES="",FORMAT="image/png",TRANSPARENT="TRUE"))
for path in [f"/tiles/buildings/{z}/{x}/{y}.png?",f"/composite/{z}/{x}/{y}.png?layers=forest,water,roads,buildings&","/wms?"+q+"&"]:
    a,at=get(path+"renderer=gpu");b,bt=get(path+"renderer=cpu")
    aa=Image.open(io.BytesIO(a)).convert("RGBA");bb=Image.open(io.BytesIO(b)).convert("RGBA")
    assert aa.size==bb.size and aa.getchannel("A").getbbox(),path
    assert aa.tobytes()==bb.tobytes(),f"CUDA/CPU RGBA differs: {path}"
    c,ct=get(path+"renderer=gpu");assert c==a
    print(f"Actual CUDA/CPU exact RGBA {path}: CUDA first {at:.3f}s, CPU first {bt:.3f}s, CUDA repeat {ct:.3f}s (incl. HTTP/cache; not a controlled benchmark)")
print("Physical CUDA root demo HTTP smoke PASS")
