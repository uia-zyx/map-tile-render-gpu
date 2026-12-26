"""Actual native ordered symbol passes, persistence, WMS and Studio browser."""
import contextlib, copy, io, json, os, socket, subprocess, sys, tempfile, time
from pathlib import Path
import urllib.parse
from PIL import Image
from style_expressions_http_smoke import ok, request, rgba, same, ll, feature, O

BIN=Path(sys.argv[1]).resolve(); ROOT=Path(__file__).resolve().parents[1]
OUT=Path(sys.argv[2]).resolve() if len(sys.argv)>2 else None
if OUT:OUT.mkdir(parents=True,exist_ok=True)
P="/api/projects/passes"
BASE={"fill":[0,0,0,0],"stroke":[0,0,0,1],"width":12,"point":[0,0,0,0],"radius":0,"generalize":False}
def rule(title,stroke=(0,0,0,0),width=0,fill=(0,0,0,0),mode="all",conditions=None,z=(0,22)):
    return dict(title=title,stroke=list(stroke),width=width,fill=list(fill),mode=mode,conditions=conditions or [],min_zoom=z[0],max_zoom=z[1])
def cond(field,op,value):
    return dict(input={"kind":"field","field":field},op=op,value=value)

def fixture(root):
    roads=[feature({"tags.kind":"major","tags":{"kind":"minor"},"speed":"30"},"LineString",[ll(18,100),ll(238,100)]),
           feature({"tags":{"kind":"minor"},"speed":15},"LineString",[ll(128,20),ll(128,180)])]
    areas=[feature({"kind":"park"},"Polygon",[[ll(20,185),ll(70,185),ll(70,238),ll(20,238),ll(20,185)],[ll(35,200),ll(35,223),ll(55,223),ll(55,200),ll(35,200)]]),
           feature({"kind":"water"},"Polygon",[[ll(85,185),ll(135,185),ll(135,238),ll(85,238),ll(85,185)]]),
           feature({},"Polygon",[[ll(150,185),ll(200,185),ll(200,238),ll(150,238),ll(150,185)]])]
    datasets={"roads":roads,"areas":areas,"points":[feature({},"Point",ll(220,200))]}
    layers=[]
    for name,features in datasets.items():
        path=name+".geojson";(root/path).write_text(json.dumps({"type":"FeatureCollection","features":features}))
        layers.append(dict(id=name,title={"roads":"Crossings","areas":"Surfaces","points":"Points"}[name],kind="geojson",path=path,style=BASE,visible=name!="points"))
    lon,lat=ll(128,128)
    (root/"config.json").write_text(json.dumps(dict(renderer="cpu",view=dict(lon=lon,lat=lat,zoom=2),layers=layers)))

@contextlib.contextmanager
def renderer(root):
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    url=f"http://127.0.0.1:{port}"
    env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
    env.update(MAP_CONFIG=str(root/"config.json"),MAP_RENDERER="cpu",MAP_BIND=f"127.0.0.1:{port}",
        MAP_PROJECTS_DIR=str(root/"projects"),MAP_WEB_DIST=str(ROOT/"web/dist"),MAP_MVT_ENABLE="1",MAP_AI_ENABLE="0")
    log=root/"server.log"
    with log.open("wb") as stream:
        proc=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=stream,stderr=subprocess.STDOUT)
        try:
            for _ in range(150):
                assert proc.poll() is None,"server exited"
                try:
                    if request(url,"/healthz")[0]==200:break
                except OSError:pass
                time.sleep(.1)
            else:raise AssertionError("renderer readiness")
            yield url
        except BaseException:
            stream.flush();print(log.read_text(errors="replace")[-6000:],file=sys.stderr);raise
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()

def active(base,project=P):return json.loads(ok(base,project))
def png(base,layer,project=P,z=2,x=2,y=2):
    return rgba(ok(base,f"{project}/tiles/{layer}/{z}/{x}/{y}.png?renderer=cpu"))
def main(root):
    fixture(root)
    with renderer(root) as b:
        assert json.loads(ok(b,"/healthz"))["style_features"]["symbol_passes"]
        ok(b,P,"POST",{"title":"Native pass fixture","clone_configured":True})
        draft=active(b)["active"]
        roads=[rule("Casing",(0,0,0,1),12),
           rule("Inner",(1,1,1,1),6,mode="any",conditions=[cond("tags.kind","eq","major"),cond("speed","gte",15)]),
           rule("Highlight",(1,0,0,1),2,conditions=[cond("tags.kind","eq","major"),cond("speed","gte",20)],z=(3,22))]
        areas=[rule("Base fill",fill=(0,0,1,1)),
            rule("Park",fill=(0,1,0,1),conditions=[cond("kind","eq","park")]),
            rule("Other",fill=(1,1,0,1),mode="none",conditions=[cond("kind","eq","park"),cond("kind","eq","water")])]
        by_id={n["id"]:n for n in draft["nodes"]}
        by_id["roads"]["style"]={**BASE,"symbol_passes":roads}
        by_id["areas"]["style"]={**BASE,"symbol_passes":areas}
        ok(b,P,"PUT",draft)
        styles=active(b)["active"]
        assert styles["nodes"][0]["style"]
        meta_layers={l["id"]:l for l in json.loads(ok(b,P+"/layers"))}
        assert not meta_layers["roads"]["mvt_eligible"] and not meta_layers["roads"]["queryable"]
        assert meta_layers["roads"]["style"]["symbol_passes"]==roads
        img=png(b,"roads")
        # A per-feature paint loop produces a black interruption here: the
        # vertical casing covers the horizontal inner lane. Global passes do not.
        assert img.getpixel((124,100))==(255,255,255,255),img.getpixel((124,100))
        assert img.getpixel((100,104))==(0,0,0,255)
        assert img.getpixel((100,110))[3]==0
        # Exact dotted key wins over contradictory nested tag; ordered numeric
        # comparison accepts bounded numeric strings, zoom range is respected.
        high=png(b,"roads",z=3,x=4,y=4)
        assert high.getpixel((150,200))==(255,0,0,255)
        surf=png(b,"areas")
        assert surf.getpixel((25,190))==(0,255,0,255)
        assert surf.getpixel((45,210))[3]==0,"polygon hole must survive every pass"
        assert surf.getpixel((100,210))==(0,0,255,255)
        assert surf.getpixel((170,210))==(255,255,0,255)
        params=dict(layers="areas,roads",priorities="0,0",buffer=0,renderer="cpu")
        comp=P+"/composite/2/2/2.png?"+urllib.parse.urlencode(params)
        baseline=ok(b,comp)
        span=2*O/4;bbox=[0,-span,span,0]
        wms=P+"/wms?"+urllib.parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",
            BBOX=",".join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS="areas,roads",STYLES="",FORMAT="image/png",
            TRANSPARENT="TRUE",DECLUTTER="shared",BUFFER=0,PRIORITIES="0,0",renderer="cpu"))
        same(rgba(baseline),rgba(ok(b,wms)))
        meta=P+"/metatiles/2/2/2.png?"+urllib.parse.urlencode({**params,"span":2})
        full=Image.open(io.BytesIO(ok(b,meta))).convert("RGBA")
        assert full.size==(512,512)
        same(rgba(baseline),rgba(ok(b,meta+"&crop_x=0&crop_y=0")))
        same(rgba(baseline),full.crop((0,0,256,256)))
        # Linked definitions and snapshots retain typed paint and existing
        # history rollback validates the exact persisted rules.
        linked=copy.deepcopy(styles);linked["style_library"]=[{"id":"pass-library","title":"Road passes","style":by_id["roads"]["style"]}]
        next(n for n in linked["nodes"] if n["id"]=="roads")["style_ref"]="pass-library"
        ok(b,P,"PUT",linked);before=active(b)
        changed=copy.deepcopy(before["active"]);changed["style_library"][0]["style"]["symbol_passes"].reverse()
        next(n for n in changed["nodes"] if n["id"]=="roads")["style"]=copy.deepcopy(changed["style_library"][0]["style"])
        ok(b,P,"PUT",changed);after=active(b)
        assert png(b,"roads").getpixel((124,100))==(0,0,0,255)
        ok(b,P+"/history/"+before["revision"]+"/rollback","POST",{"expected_revision":after["revision"]})
        assert active(b)["active"]==before["active"]
        same(img,png(b,"roads"))
        good=active(b)
        for invalid in [[],roads*3,[{**roads[0],"min_zoom":10,"max_zoom":2}],[{**roads[0],"width":65}],[{**roads[0],"conditions":[{"input":{"kind":"field","field":"a..b"},"op":"eq","value":"x"}]}],[{**roads[0],"mode":"none"}]]:
            bad=copy.deepcopy(good["active"]);road=next(n for n in bad["nodes"] if n["id"]=="roads");road.pop("style_ref",None);road["style"]["symbol_passes"]=invalid
            status,err=request(b,P,"PUT",bad);assert status in (400,422),(status,err[:200])
        bad=copy.deepcopy(good["active"]);next(n for n in bad["nodes"] if n["id"]=="points")["style"]["symbol_passes"]=roads
        status,err=request(b,P,"PUT",bad);assert status in (400,422),(status,err[:200])
        assert active(b)==good
        if OUT:
            img.save(OUT/"symbol-passes-crossings.png");surf.save(OUT/"symbol-passes-surfaces.png")
            full.save(OUT/"symbol-passes-metatile.png")
            ok(b,"/api/projects/browserpasses","POST",{"title":"Studio symbol passes","clone_configured":True})
            subprocess.run(["node",str(ROOT/"tests/symbol_passes_browser_smoke.mjs"),b,str(OUT)],check=True,timeout=160)
        persisted=active(b)
    with renderer(root) as b:
        assert active(b)==persisted
        assert ok(b,comp)==baseline
    print("SYMBOL PASSES HTTP PASS: ordered global crossing paint, strict typed nested fields, range/boolean modes, polygon holes, PNG/WMS/metatile, link/rollback/restart, invalid or point rejection")

if __name__=="__main__":
    with tempfile.TemporaryDirectory(prefix="symbol-passes-") as directory:main(Path(directory))
