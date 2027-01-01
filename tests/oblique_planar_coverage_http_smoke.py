"""Actual native CPU nadir PNG oracle for physical subpixel road coverage.
Synthetic geometry only; no external data, GPU or GDAL needed.
Usage: python tests/oblique_planar_coverage_http_smoke.py BIN
"""
import json, math, os, socket, subprocess, sys, tempfile, time
from pathlib import Path
from urllib.request import urlopen
from io import BytesIO
from PIL import Image

binary=Path(sys.argv[1]).resolve()
WORLD=20037508.342789244
z=10; x=512; y=511; m=2*WORLD/(256*2**z)
def lonlat(gx,gy):
    wx=gx*m-WORLD;wy=WORLD-gy*m
    return [math.degrees(wx/6378137),math.degrees(math.atan(math.sinh(wy/6378137)))]
features=[]
for row,width,phase in [(100,1,.07),(120,2,.42),(140,5,.81)]:
    features.append({"type":"Feature","properties":{"highway":"path","category":"path","width":str(width)},
                     "geometry":{"type":"LineString","coordinates":[lonlat(x*256+30,y*256+row+phase),lonlat(x*256+220,y*256+row+phase)]}})
with tempfile.TemporaryDirectory(prefix="rustmap-planar-area-") as directory:
    tmp=Path(directory)
    (tmp/"roads.geojson").write_text(json.dumps({"type":"FeatureCollection","features":features}))
    (tmp/"config.json").write_text(json.dumps({"renderer":"cpu","layers":[{"id":"roads","title":"Roads","kind":"geojson","path":"roads.geojson","visible":True,
       "style":{"stroke":[.078,.078,.078,1],"width":1,"generalize":False,"scene3d":{"role":"ground","source_detail":True,"color":[20,20,20],"road_appearance":{}}}}]}))
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
    env.update(MAP_CONFIG=str(tmp/"config.json"),MAP_RENDERER="cpu",MAP_OBLIQUE_BACKEND="cpu",MAP_BIND=f"127.0.0.1:{port}",
               MAP_PROJECTS_DIR=str(tmp/"projects"),MAP_AI_ENABLE="0")
    def get(path):
        with urlopen(f"http://127.0.0.1:{port}"+path,timeout=60) as r:
            return r.read(),{k.lower():v for k,v in r.headers.items()}
    with (tmp/"server.log").open("wb") as log:
        proc=subprocess.Popen([str(binary)],cwd=tmp,env=env,stdout=log,stderr=subprocess.STDOUT)
        try:
            for _ in range(500):
                assert proc.poll() is None
                try:get("/healthz");break
                except OSError:time.sleep(.1)
            else:raise AssertionError("renderer not ready")
            ordinary=f"/tiles/roads/{z}/{x}/{y}.png";before=get(ordinary)[0]
            p=f"/tiles3d/{z}/{x}/{y}.png?dem=off&lighting=day&tilt=0&azimuth=135"
            plain,ph=get(p+"&quality=performance")
            assert "x-map-3d-coverage" not in ph
            _,ah=get(p+"&quality=auto");assert "x-map-3d-coverage" not in ah
            analytic,h=get(p+"&quality=high")
            assert h["x-map-3d-coverage"]=="conservative-planar-v1"
            assert int(h["x-map-3d-coverage-resolved"])>=570 and h["x-map-3d-coverage-fallback"]=="0"
            assert h["x-map-3d-coverage-exhausted"]=="false"
            old=Image.open(BytesIO(plain)).convert("RGBA");new=Image.open(BytesIO(analytic)).convert("RGBA")
            for row,expected in [(100,(228,230,210,255)),(120,(228,230,210,255)),(140,(226,228,208,255))]:
                assert old.getpixel((100,row))==(229,231,211,255)
                assert new.getpixel((100,row))==expected,(row,new.getpixel((100,row)))
                assert new.getpixel((100,row+1))==(229,231,211,255),"don't widen road"
            warm,wh=get(p+"&quality=high");assert warm==analytic and wh["x-map-3d-cache"]=="hit"
            assert get(ordinary)[0]==before
            _,tilted=get(p.replace("tilt=0","tilt=45")+"&quality=high");assert "x-map-3d-coverage" not in tilted
            print("physical planar subpixel coverage verified, no ordinary 2D change")
        finally:proc.terminate();proc.wait(timeout=10)
