"""Actual project renderer checks for ordered point components and dash phase."""
import copy,json,sys,tempfile,subprocess,urllib.parse
from pathlib import Path
from style_expressions_http_smoke import ok,request,rgba,same,ll,feature,O
from symbol_passes_http_smoke import renderer
ROOT=Path(__file__).resolve().parents[1]
OUT=Path(sys.argv[2]).resolve()
P="/api/projects/pointline"
BASE={"fill":[0,0,0,0],"stroke":[1,0,0,1],"width":4,"point":[1,0,0,1],"radius":12,"generalize":False}
COMP=[dict(shape="square",radius=12,color=[1,0,0,1],offset=[0,0],angle=45),dict(shape="circle",radius=4,color=[0,0,1,1],offset=[8,0],angle=0)]
DASH=dict(cap="butt",join="round",miter_limit=2,width_stops=[],dash_pattern=dict(segments=[8,4,2,6],offset=3))

def run(root):
    layers=[]
    for name,title,geometry,coords in [("points","Editable points","Point",ll(120,130)),("lines","Editable lines","LineString",[ll(20,50),ll(235,50)])]:
        path=name+".geojson"
        (root/path).write_text(json.dumps({"type":"FeatureCollection","features":[feature({},geometry,coords)]}))
        layers.append(dict(id=name,title=title,kind="geojson",path=path,style=BASE,visible=True))
    lon,lat=ll(128,128)
    (root/"config.json").write_text(json.dumps(dict(renderer="cpu",view=dict(lon=lon,lat=lat,zoom=2),layers=layers)))
    OUT.mkdir(parents=True,exist_ok=True)
    with renderer(root) as b:
        ok(b,P,"POST",{"title":"Native components","clone_configured":True})
        draft=json.loads(ok(b,P))["active"]
        nodes={n["id"]:n for n in draft["nodes"]}
        nodes["points"]["style"]={**BASE,"point":[0,0,0,0],"radius":0,"symbol":dict(shape="circle",anchor="center",components=COMP)}
        nodes["lines"]["style"]={**BASE,"line_options":DASH}
        ok(b,P,"PUT",draft)
        saved=json.loads(ok(b,P))
        meta={l["id"]:l for l in json.loads(ok(b,P+"/layers"))}
        assert not meta["points"]["mvt_eligible"] and not meta["lines"]["mvt_eligible"]
        p=rgba(ok(b,P+"/tiles/points/2/2/2.png?renderer=cpu"));l=rgba(ok(b,P+"/tiles/lines/2/2/2.png?renderer=cpu"))
        assert p.getpixel((120,130))==(255,0,0,255)
        assert p.getpixel((128,130))==(0,0,255,255)
        assert p.getpixel((135,130))==(255,0,0,255)
        assert p.getpixel((139,130))[3]==0
        for x,a in [(22,255),(26,0),(30,255),(34,0)]:assert l.getpixel((x,50))[3]==a,(x,l.getpixel((x,50)))
        comp=P+"/composite/2/2/2.png?"+urllib.parse.urlencode(dict(layers="lines,points",priorities="0,0",buffer=0,renderer="cpu"))
        baseline=ok(b,comp);merged=rgba(baseline)
        assert merged.getpixel((128,130))==(0,0,255,255)
        span=2*O/4;bbox=[0,-span,span,0]
        wms=P+"/wms?"+urllib.parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX=",".join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS="lines,points",STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",DECLUTTER="shared",BUFFER=0,PRIORITIES="0,0",renderer="cpu"))
        same(merged,rgba(ok(b,wms)))
        for layer,key,val in [("points","symbol",{**nodes["points"]["style"]["symbol"],"components":COMP*5}),("lines","line_options",{**DASH,"dash_pattern":{"segments":[8,4,2],"offset":0}})]:
            invalid=copy.deepcopy(saved["active"]);next(n for n in invalid["nodes"] if n["id"]==layer)["style"][key]=val
            status,err=request(b,P,"PUT",invalid);assert status in (400,422),(status,err[:200])
        assert json.loads(ok(b,P))==saved
        merged.save(OUT/"point-line-style-native.png")
        ok(b,"/api/projects/browsercomponents","POST",{"title":"Studio components","clone_configured":True})
        subprocess.run(["node",str(ROOT/"tests/point_line_components_browser_smoke.mjs"),b,str(OUT)],check=True,timeout=160)
    with renderer(root) as b:
        assert json.loads(ok(b,P))==saved
        same(rgba(baseline),rgba(ok(b,comp)))
    print("POINT LINE COMPONENTS HTTP PASS: ordered rotating offset markers, phase-adjusted custom dash, exact shared WMS, strict validation, persistence and restart")
if __name__=="__main__":
    with tempfile.TemporaryDirectory(prefix="pointline-components-") as directory:run(Path(directory))
