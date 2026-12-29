"""Render real database layers by public tile and WMS endpoints."""
import io,json,math,sys,urllib.parse,urllib.request
from pathlib import Path
from PIL import Image

base,mode,out=sys.argv[1:]
out=Path(out);out.mkdir(parents=True,exist_ok=True)
from tegola_regional_gate import RegionalGate
gate=RegionalGate(base) if mode=="direct" else None
scoped=gate.clone_configured() if gate else ""
def get(path):
    if gate and path.startswith(("/composite/","/tiles/","/wms?")):path=scoped+path
    with urllib.request.urlopen(base+path,timeout=120) as res:return res.read()
def png(raw):
    im=Image.open(io.BytesIO(raw)).convert("RGBA")
    assert im.size==(256,256);return im
health=json.loads(get("/healthz"));assert health["backend"]=="cpu"
layers={x["id"]:x for x in json.loads(get("/layers"))}
assert "mid-buildings" not in layers
assert {"buildings","major-roads","overview-major-roads","water","places"}<=layers.keys()
source="regional" if mode=="direct" else "classic-osm"
for table,expected in (("areas","planet_osm_polygon"),("lines","planet_osm_line"),("points","planet_osm_point")):
    meta=json.loads(get(f"/api/catalog/{source}/{table}"))
    assert meta["table"]==expected and meta["geometry_column"]=="way" and meta["srid"]==3857,meta
for z in (9,12,15,16):
    before=gate.query_counts() if gate else None
    n=2**z
    x=int((37.62+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(54.19)))/math.pi)/2*n)
    visible=[id for id,v in layers.items() if v["visible"] and v["min_zoom"]<=z<=v["max_zoom"]]
    priorities=",".join(map(str,range(len(visible))))
    q=urllib.parse.urlencode(dict(layers=",".join(visible),renderer="cpu",priorities=priorities,buffer=4))
    full=png(get(f"/composite/{z}/{x}/{y}.png?"+q))
    assert full.getchannel("R").getextrema()[0]<220,(mode,z)
    origin=20037508.342789244;span=2*origin/n
    bbox=[-origin+x*span,origin-(y+1)*span,-origin+(x+1)*span,origin-y*span]
    wms=urllib.parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",
                                  BBOX=",".join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS=",".join(visible),
                                  STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",DECLUTTER="shared",BUFFER=4,
                                  PRIORITIES=priorities,renderer="cpu"))
    assert full.tobytes()==png(get("/wms?"+wms)).tobytes(),(mode,z)
    full.save(out/f"{mode}-z{z}.png")
    if gate:
        after=gate.query_counts();assert after['direct']==before['direct'],(z,before,after)
        # Bypass final PNG by using the existing draft render request, with
        # precisely the same saved opacity and layer order. This measures
        # vector-cache reuse rather than only final image cache hits.
        body={'layers':[{'id':i,'opacity':layers[i]['opacity']} for i in visible],
              'renderer':'cpu','buffer':4,'priorities':list(range(len(visible)))}
        path=scoped+f'/composite/{z}/{x}/{y}.png'
        actual=png(gate.request(path,body,'POST')[1]);assert full.tobytes()==actual.tobytes(),(z,'saved/draft native parity')
        assert gate.query_counts()==after,(z,'warm source path performed SQL',after,gate.query_counts())

    if z==15:
        for id in ("buildings","major-roads"):
            im=png(get(f"/tiles/{id}/{z}/{x}/{y}.png?renderer=cpu"));assert im.getchannel("A").getbbox(),(mode,id)
print(mode,"real PNG+WMS exact parity across z9/12/15/16")

if gate:gate.verify_no_direct()
