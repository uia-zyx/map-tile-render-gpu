"""Actual project renderer checks for ordered point components and dash phase."""
import copy,io,json,sys,tempfile,subprocess,urllib.parse
from PIL import Image
from pathlib import Path
from style_expressions_http_smoke import ok,request,rgba,same,ll,feature,O
from symbol_passes_http_smoke import renderer
ROOT=Path(__file__).resolve().parents[1]
OUT=Path(sys.argv[2]).resolve()
P="/api/projects/pointline"
BASE={"fill":[0,0,0,0],"stroke":[1,0,0,1],"width":4,"point":[1,0,0,1],"radius":12,"generalize":False}
COMP=[dict(shape="square",radius=12,color=[1,0,0,1],offset=[0,0],angle=45),dict(shape="circle",radius=4,color=[0,0,1,1],offset=[8,0],angle=0)]
DASH=dict(cap="butt",join="round",miter_limit=2,width_stops=[],dash_pattern=dict(segments=[8,4,2,6],offset=3))

M="/api/projects/geometrymarkers"
MARKERS=dict(placement="interval",orientation="tangent",spacing_px=32,phase_px=16,min_zoom=2,max_zoom=2,components=[
    dict(shape="square",radius=9,color=[1,0,0,1],offset=[0,0],angle=0),
    dict(shape="circle",radius=3,color=[0,0,1,1],offset=[10,0],angle=0)])
MARKER_BASE={**BASE,"point":[0,0,0,0],"radius":0,"stroke":[0,0,0,0],"width":0}
def marker_checks(b):
    ok(b,M,"POST",{"title":"Native geometry marker placement","clone_configured":True})
    draft=json.loads(ok(b,M))["active"];nodes={n["id"]:n for n in draft["nodes"]}
    nodes["path"]["visible"]=True;nodes["area"]["visible"]=True
    nodes["path"]["style"]={**MARKER_BASE,"line_options":dict(markers=copy.deepcopy(MARKERS))}
    nodes["area"]["style"]={**MARKER_BASE,"line_options":dict(markers={**MARKERS,"placement":"interior","orientation":"screen","components":[dict(shape="circle",radius=4,color=[1,0,0,1],offset=[0,0],angle=0)]})}
    ok(b,M,"PUT",draft)
    assert not next(l for l in json.loads(ok(b,M+"/layers")) if l["id"]=="path")["mvt_eligible"]
    def tile(id,z=2,x=2,y=2):return rgba(ok(b,M+f"/tiles/{id}/{z}/{x}/{y}.png?renderer=cpu"))
    def query(x,y,span=1):
        m=2*O/4;bbox=[-O+x*m,O-(y+span)*m,-O+(x+span)*m,O-y*m]
        return M+"/wms?"+urllib.parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX=",".join(map(str,bbox)),WIDTH=256*span,HEIGHT=256*span,LAYERS="path",STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",DECLUTTER="shared",BUFFER=0,PRIORITIES="0",renderer="cpu"))
    left=tile("path");right=tile("path",x=3)
    # First interval from the source start (20 px + 16 px phase).
    for pos,color in [((36,50),(255,0,0,255)),((46,50),(0,0,255,255)),((52,50),(0,0,0,0)),((68,50),(255,0,0,255))]:
        assert left.getpixel(pos)==color,(pos,left.getpixel(pos),color)
    # Along-tangent frame rotates component offsets on the diagonal, not
    # merely the shape. Source distance 16+7*32=240 is 40px into the diagonal.
    assert left.getpixel((255,85))[:3]==(0,0,255),left.getpixel((255,85))
    assert right.getpixel((0,86))[:3]==(0,0,255),right.getpixel((0,86))
    same(left,rgba(ok(b,query(2,2))));same(right,rgba(ok(b,query(3,2))))
    full=Image.open(io.BytesIO(ok(b,M+"/metatiles/2/2/2.png?span=2&layers=path&priorities=0&buffer=0&renderer=cpu"))).convert("RGBA")
    assert full.size==(512,512);same(left,full.crop((0,0,256,256)));same(right,full.crop((256,0,512,256)))
    assert not tile("path",z=1,x=1,y=1).getchannel("A").getbbox()
    assert not tile("path",z=3,x=4,y=4).getchannel("A").getbbox()
    inside=tile("area");box=inside.getchannel("A").getbbox();assert box and box[2]-box[0]<=10 and box[3]-box[1]<=10,box
    center=((box[0]+box[2])//2,(box[1]+box[3])//2)
    assert not (90<center[0]<166 and 90<center[1]<166),center
    assert inside.getpixel((128,128))[3]==0
    interval=copy.deepcopy(json.loads(ok(b,M))["active"])
    for mode,orientation,checks in [
      ("start","screen",[(20,50,(255,0,0,255)),(30,50,(0,0,255,255)),(68,50,(0,0,0,0))]),
      ("vertices","tangent",[(20,50,(255,0,0,255)),(220,50,(255,0,0,255)),(227,57,(0,0,255,255)),(68,50,(0,0,0,0))]),
      ("end","perpendicular",[])]:
        next(n for n in draft["nodes"] if n["id"]=="path")["style"]["line_options"]["markers"].update(placement=mode,orientation=orientation)
        ok(b,M,"PUT",draft);l=tile("path")
        for x,y,c in checks:assert l.getpixel((x,y))==c,(mode,x,y,l.getpixel((x,y)),c)
        if mode=="end":
            assert not l.getchannel("A").getbbox();r=tile("path",x=3)
            assert r.getpixel((214,170))==(255,0,0,255) and r.getpixel((214,180))==(0,0,255,255)
    ok(b,M,"PUT",interval);saved=json.loads(ok(b,M))
    for patch in [dict(spacing_px=7),dict(components=[]),dict(components=MARKERS["components"]*5),dict(orientation="unknown"),dict(placement="interior",orientation="tangent")]:
        invalid=copy.deepcopy(interval);next(n for n in invalid["nodes"] if n["id"]=="path")["style"]["line_options"]["markers"].update(patch)
        status,raw=request(b,M,"PUT",invalid);assert status in (400,422),(patch,status,raw[:200])
    assert json.loads(ok(b,M))==saved
    same(left,tile("path"));same(right,tile("path",x=3))
    full.crop((0,0,512,256)).save(OUT/"geometry-markers-adjacent-native.png")
    inside.save(OUT/"geometry-marker-interior-native.png")
    print("GEOMETRY MARKERS NATIVE PASS: full-path phase and rotated component offsets, two adjacent XYZ exact shared WMS and 2x2 metatile crops, start/end/vertices, polygon-hole-safe interior, scale and invalid config")
    return saved,left,right

def run(root):
    layers=[]
    for name,title,geometry,coords in [("points","Editable points","Point",ll(120,130)),("lines","Editable lines","LineString",[ll(20,50),ll(235,50)])]:
        path=name+".geojson"
        (root/path).write_text(json.dumps({"type":"FeatureCollection","features":[feature({},geometry,coords)]}))
        layers.append(dict(id=name,title=title,kind="geojson",path=path,style=BASE,visible=True))
    fixtures={"path":feature({},"LineString",[ll(20,50),ll(220,50),ll(340,170),ll(470,170)]),
              "area":feature({},"Polygon",[[ll(20,20),ll(236,20),ll(236,236),ll(20,236),ll(20,20)],
                [ll(90,90),ll(90,166),ll(166,166),ll(166,90),ll(90,90)]])}
    for id,f in fixtures.items():
        path=id+".geojson";(root/path).write_text(json.dumps({"type":"FeatureCollection","features":[f]}))
        layers.append(dict(id=id,title=id,kind="geojson",path=path,style=MARKER_BASE,visible=False))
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
        marker_saved,marker_left,marker_right=marker_checks(b)
        ok(b,"/api/projects/browsercomponents","POST",{"title":"Studio components","clone_configured":True})
        subprocess.run(["node",str(ROOT/"tests/point_line_components_browser_smoke.mjs"),b,str(OUT)],check=True,timeout=160)
    with renderer(root) as b:
        assert json.loads(ok(b,P))==saved
        same(rgba(baseline),rgba(ok(b,comp)))
        assert json.loads(ok(b,M))==marker_saved
        same(marker_left,rgba(ok(b,M+"/tiles/path/2/2/2.png?renderer=cpu")))
        same(marker_right,rgba(ok(b,M+"/tiles/path/2/3/2.png?renderer=cpu")))
    print("POINT LINE COMPONENTS HTTP PASS: ordered rotating offset markers, phase-adjusted custom dash, exact shared WMS, strict validation, persistence and restart")
if __name__=="__main__":
    with tempfile.TemporaryDirectory(prefix="pointline-components-") as directory:run(Path(directory))
