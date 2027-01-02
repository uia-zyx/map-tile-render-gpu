"""Actual native seasonal CPU PNG: classified snow, not a blanket RGB filter."""
import json, math, os, socket, subprocess, sys, tempfile, time
from pathlib import Path
from urllib.request import urlopen
from io import BytesIO
from PIL import Image

binary=Path(sys.argv[1]).resolve(); z=17; x=1<<16; y=x-1
WORLD=20037508.342789244; m=2*WORLD/(256*2**z)
def ll(px,py):
    wx=(x*256+px)*m-WORLD;wy=WORLD-(y*256+py)*m
    return [math.degrees(wx/6378137),math.degrees(math.atan(math.sinh(wy/6378137)))]
def fixture(root):
    layers=[]
    for i,(name,tag,material,color,role) in enumerate([
        ("grass",{"landuse":"grass"},"grass",[61,108,76],"ground"),
        ("forest",{"landuse":"forest"},"ground",[61,108,76],"ground"),
        ("crop",{"landuse":"farmland"},"ground",[161,154,145],"ground"),
        ("water",{"natural":"water","landuse":"grass"},"water",[35,85,130],"ground"),
        ("road",{"landuse":"grass"},"asphalt",[50,55,60],"ground"),
        ("unknown",{"custom":"unclassified-fixture"},"ground",[130,115,98],"ground"),
        ("roof",{"building":"yes","height":"5"},"masonry",[130,77,59],"building"),
        ("settlement",{"landuse":"residential"},"ground",[130,115,98],"ground"),
    ]):
        left=10+(i%3)*80;top=10+(i//3)*80
        ring=[ll(left,top),ll(left+55,top),ll(left+55,top+55),ll(left,top+55),ll(left,top)]
        f={"type":"Feature","properties":tag,"geometry":{"type":"Polygon","coordinates":[ring]}}
        (root/(name+".geojson")).write_text(json.dumps({"type":"FeatureCollection","features":[f]}))
        scene={"source_detail":True,"role":role,"color":color,"material":{"kind":material}}
        if name=="forest":scene["assets"]={"asset":"forest_mix","placement":"scatter","spacing_m":7,"height_m":8,"min_zoom":19,"detail_zoom":20}
        layers.append({"id":name,"title":name,"kind":"geojson","path":name+".geojson","style":{"fill":[v/255 for v in color]+[1],"generalize":False,"scene3d":scene}})
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","layers":layers}))

with tempfile.TemporaryDirectory(prefix="rustmap-mapped-season-") as work:
    root=Path(work); fixture(root)
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
    env.update(MAP_CONFIG=str(root/"config.json"),MAP_RENDERER="cpu",MAP_OBLIQUE_BACKEND="cpu",MAP_BIND=f"127.0.0.1:{port}",MAP_PROJECTS_DIR=str(root/"projects"),MAP_AI_ENABLE="0")
    def get(path):
        with urlopen(f"http://127.0.0.1:{port}"+path,timeout=60) as r:return r.read(),{k.lower():v for k,v in r.headers.items()}
    with (root/"server.log").open("wb") as stream:
        proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=stream,stderr=subprocess.STDOUT)
        try:
            for _ in range(500):
                assert proc.poll() is None
                try:get("/healthz");break
                except OSError:time.sleep(.1)
            else:raise AssertionError("renderer not ready")
            path=f"/tiles3d/{z}/{x}/{y}.png?dem=off&lighting=day&tilt=0&azimuth=135&quality=performance"
            ordinary=f"/tiles/crop/{z}/{x}/{y}.png";before=get(ordinary)[0]
            default,_=get(path);summer,_=get(path+"&season=summer");assert summer==default
            imgs={"summer":Image.open(BytesIO(summer)).convert("RGB")}
            for season in ["spring","autumn","winter"]:
                b,h=get(path+"&season="+season);assert h["x-map-3d-detail-profile"]=="full"
                assert get(path+"&season="+season)[0]==b
                imgs[season]=Image.open(BytesIO(b)).convert("RGB")
            def p(season,i):
                return imgs[season].getpixel((35+(i%3)*80,35+(i//3)*80))
            # Protected materials and unknown ground remain identical in all seasons.
            for i in [3,4,5]:
                assert len({p(s,i) for s in imgs})==1,(i,[p(s,i) for s in imgs])
            for i in [0,1,2,6,7]:
                assert sum(p("winter",i))>sum(p("summer",i)),(i,p("winter",i),p("summer",i))
            assert p("autumn",0)[0]>p("summer",0)[0]
            assert get(ordinary)[0]==before
            print("classified seasonal PNG: grass/forest/crop/roof/settlement whitening, protected water/asphalt/unknown ground, cache and 2D stable")
        except Exception:
            stream.flush();print((root/"server.log").read_text(errors="replace")[-6000:],file=sys.stderr);raise
        finally:proc.terminate();proc.wait(timeout=10)
