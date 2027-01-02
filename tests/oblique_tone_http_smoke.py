"""Render actual PNG responses and compare tone curves on a controlled fixture.
Usage: python3 tests/oblique_tone_http_smoke.py BIN OUT [BLENDER]
Optional Blender executable tests the same sensor processing through Cycles/CPU.
"""
import io, json, math, os, socket, subprocess, sys, time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen
from urllib.error import HTTPError
from PIL import Image

binary,out=(Path(p).resolve() for p in sys.argv[1:3])
out.mkdir(parents=True,exist_ok=True)
blender=Path(sys.argv[3]).resolve() if len(sys.argv)>3 else None
z=17; x=y=2**(z-1); width=2*20037508.342789244/(2**z)
def ll(x,y):
    return [math.degrees(x/6378137),math.degrees(math.atan(math.sinh(y/6378137)))]
def write(path,value):path.write_text(json.dumps(value),encoding="utf-8")
layers=[]
for i,(grey,left,right) in enumerate([(0.12,0,width/2),(0.85,width/2,width)]):
    name=f"tone-{i}"
    geometry={"type":"Polygon","coordinates":[[ll(a,b) for a,b in [(left,-width),(right,-width),(right,0),(left,0),(left,-width)]]]}
    write(out/f"{name}.geojson",{"type":"FeatureCollection","features":[{"type":"Feature","properties":{},"geometry":geometry}]})
    layers.append({"id":name,"title":name,"kind":"geojson","path":f"{name}.geojson","visible":True,"style":{"fill":[grey,grey,grey,1],"generalize":False,"scene3d":{"role":"ground","color":[round(grey*255)]*3}}})
write(out/"config.json",{"renderer":"cpu","view":{"lon":0.001,"lat":-0.001,"zoom":z},"layers":layers})
with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
env.update(MAP_CONFIG=str(out/"config.json"),MAP_RENDERER="cpu",MAP_OBLIQUE_BACKEND="cpu",MAP_BIND=f"127.0.0.1:{port}",MAP_PROJECTS_DIR=str(out/"projects"),MAP_AI_ENABLE="0",MAP_LOG_LEVEL="info",MAP_DISK_TILE_CACHE_MODE="off",MAP_REQUIRE_HARDWARE_GPU="0")
if blender:
    env.update(MAP_BLENDER_ENABLE="1",MAP_BLENDER_DEVICE="cpu",MAP_BLENDER_EXECUTABLE=str(blender),MAP_BLENDER_TIMEOUT_SECS="180")
base=f"http://127.0.0.1:{port}"
results={}
with (out/"server.log").open("wb") as log:
    p=subprocess.Popen([str(binary)],cwd=out,env=env,stdout=log,stderr=subprocess.STDOUT)
    try:
        for i in range(600):
            assert p.poll() is None
            try:
                with urlopen(base+"/healthz",timeout=1) as r:
                    if json.load(r)["status"]=="ok":break
            except OSError:pass
            time.sleep(.1)
        else:raise AssertionError("renderer not ready")
        sensor=json.load(urlopen(base+"/tiles3d/capabilities"))["sensor"]
        assert sensor["gamma"]==[50,200] and sensor["shadows"]==[-100,100] and sensor["highlights"]==[-100,100]
        for engine in ["raster"]+(["cycles"] if blender else []):
            params={"renderer":engine,"tilt":0,"lighting":"day","sensor":"mono","layers":"tone-0,tone-1","quality":"performance"}
            if engine=="cycles":params.update(blender_device="cpu",blender_samples=4)
            url=base+f"/tiles3d/{z}/{x}/{y}.png?"
            def get(extra={}):
                with urlopen(url+urlencode(dict(params,**extra)),timeout=180) as r:
                    raw=r.read();assert r.status==200 and r.headers["content-type"]=="image/png"
                    return raw, Image.open(io.BytesIO(raw)).convert("RGBA")
            raw,img=get();neutral,ni=get({"contrast":100,"gamma":100,"shadows":0,"highlights":0})
            assert raw==neutral, "explicit neutral settings changed PNG bytes"
            ims={}
            for name,extra in [("contrast",{"contrast":150}),("gamma",{"gamma":150}),("shadows",{"shadows":100}),("highlights",{"highlights":100})]:
                encoded,img2=get(extra);assert encoded!=raw
                assert img2.size==img.size
                assert list(img2.getchannel("A").getdata())==list(img.getchannel("A").getdata())
                assert all(r==g==b for r,g,b,a in img2.getdata())
                (out/f"{engine}-{name}.png").write_bytes(encoded)
                ims[name]=list(img2.getchannel("R").getdata())
            (out/f"{engine}-neutral.png").write_bytes(raw)
            baseline=list(img.getchannel("R").getdata())
            dark=[i for i,v in enumerate(baseline) if 10<=v<=100]
            bright=[i for i,v in enumerate(baseline) if 150<=v<=245]
            assert dark and bright,(min(baseline),max(baseline))
            mean=lambda seq:sum(seq)/len(seq)
            changes={
                "contrast_dark":mean([ims["contrast"][i]-baseline[i] for i in dark]),
                "contrast_bright":mean([ims["contrast"][i]-baseline[i] for i in bright]),
                "gamma_dark":mean([ims["gamma"][i]-baseline[i] for i in dark]),
                "gamma_bright":mean([ims["gamma"][i]-baseline[i] for i in bright]),
            }
            assert changes["contrast_dark"]<0<changes["contrast_bright"],changes
            assert changes["gamma_dark"]>0 and changes["gamma_bright"]>0,changes
            for extra in [{"gamma":49},{"shadows":-101},{"highlights":101}]:
                try:get(extra)
                except HTTPError as e:assert e.code==400,(extra,e.code)
                else:raise AssertionError(f"unbounded tone setting {extra}")
            results[engine]=dict(changes,dark_pixels=len(dark),bright_pixels=len(bright),neutral_exact=True,alpha_exact=True)
    finally:
        p.terminate();p.wait(timeout=15)
write(out/"metrics.json",results);print(json.dumps(results,indent=2))
