"""Actual PBF-derived point evidence plus deterministic rendered silhouettes.

This is a non-certified civilian presentation. Zero count classes are
reported as absent; no invented coordinates, synthetic regional objects,
or external tile images. The native Rust test separately checks exact tags
and halo on test-only glyphs.
"""
import copy,hashlib,io,json,math,sys,urllib.error,urllib.parse,urllib.request
from pathlib import Path
from PIL import Image,ImageDraw
base,out,evidence_file=sys.argv[1:4]
id_column=sys.argv[4] if len(sys.argv)>4 else "id"
assert id_column in ("id","osm_id")
out=Path(out);out.mkdir(parents=True,exist_ok=True)
data=json.loads(Path(evidence_file).read_text())
assert isinstance(data,list) and len(data)==15
assert all(isinstance(d["count"],int) and d["count"]>=0 and bool(d["sample"])==(d["count"]>0) for d in data)
O=20037508.342789244
key="ci-soviet-point-marks";P="/api/projects/"+key

from tegola_regional_gate import RegionalGate
gate=RegionalGate(base) if id_column=="id" else None
def req(path,method="GET",body=None):
    if gate is not None:
        if body is not None and path.startswith("/api/projects/") and path.count("/")==3:gate.invalidate(path)
        gate.before_render(path)
    r=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={"Content-Type":"application/json"})
    try:
        with urllib.request.urlopen(r,timeout=180) as res:return res.read()
    except urllib.error.HTTPError as error:
        raise AssertionError((path,error.code,error.read()[:500])) from error
def js(path,method="GET",body=None):return json.loads(req(path,method,body))
def img(raw):return Image.open(io.BytesIO(raw)).convert("RGBA")
def pixel_tile(xy,z):
    n=2**z
    unit=2*O/n
    x=int((xy[0]+O)/unit);y=int((O-xy[1])/unit)
    return x,y,[-O+x*unit,O-(y+1)*unit,-O+(x+1)*unit,O-y*unit]
def rgba_equal(a,b):
    return a.size==b.size and all(x==y or (not x[3] and not y[3]) for x,y in zip(a.getdata(),b.getdata()))
def tile(layer,z,x,y):return img(req(P+f"/tiles/{layer}/{z}/{x}/{y}.png?renderer=cpu"))
def composite(ids,z,x,y):
    q=urllib.parse.urlencode(dict(layers=",".join(ids),priorities=",".join(map(str,range(len(ids)))),buffer=4,renderer="cpu"))
    return img(req(P+f"/composite/{z}/{x}/{y}.png?"+q))
def wms(ids,bbox):
    q=urllib.parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX=",".join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS=",".join(ids),STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",DECLUTTER="shared",BUFFER=4,PRIORITIES=",".join(map(str,range(len(ids)))),renderer="cpu"))
    return img(req(P+"/wms?"+q))
originals={p["id"]:js("/api/projects/"+p["id"])["active"] for p in js("/api/projects")["projects"]}
assert key not in originals
draft=js(P,"POST",{"title":"Actual historical point marks","preset":"soviet-civil"})["active"]
styles={n["id"]:n for n in draft["nodes"]}
for layer in ("poi","local-poi","detail-points","trees"):
    if layer in styles:
        s=styles[layer]["style"]
        assert styles[layer]["visible"] and s["civil_symbols"] and s["civil_symbols_monochrome"] and s["civil_symbols_historical"]
        assert not s.get("civil_symbols_fallback",False) and s["point_outline"]=={"color":[1.,1.,1.,1.],"width":.8}
# Show all classes with genuine records, including uncommon ones; zero
# classes remain count-only. Sample ids never leave the CI fixture.
evidence=[];pairs=[]
for row in data:
    summary={"class":row["class"],"actual_point_rows":row["count"]}
    if not row["count"]:evidence.append(summary);continue
    sample=row["sample"][0];layer=sample["layer"];assert layer in styles
    # Isolate this actual row by a typed project filter. The configured
    # catalogue predicate is still inherited and the source geometry unchanged.
    d=copy.deepcopy(draft)
    node=next(n for n in d["nodes"] if n["id"]==layer)
    node["filter"]={"op":"eq","column":id_column,"value":sample["id"]};node["style"].pop("label",None)
    js(P,"PUT",d)
    z=20;x,y,bbox=pixel_tile(sample["xy"],z)
    after=tile(layer,z,x,y)
    assert after.size==(256,256)
    # A feature might lie on a tile edge. Use a neighboring tile for actual
    # evidence if this half of its tiny silhouette lacks both colours.
    def counts(im):
        return (sum(1 for r,g,b,a in im.getdata() if a>=128 and max(r,g,b)<90),
                sum(1 for r,g,b,a in im.getdata() if a>=48 and min(r,g,b)>220))
    if min(counts(after))==0:
        n=2**z;span=2*O/n
        for xx,yy in ((x-1,y),(x+1,y),(x,y-1),(x,y+1),(x-1,y-1),(x+1,y+1),(x+1,y-1),(x-1,y+1)):
            if not (0<=xx<n and 0<=yy<n):continue
            candidate=tile(layer,z,xx,yy)
            if min(counts(candidate))>0:
                x,y=xx,yy;after=candidate;bbox=[-O+x*span,O-(y+1)*span,-O+(x+1)*span,O-y*span];break
    black,halo=counts(after)
    assert black>0 and halo>0,(row["class"],layer,black,halo)
    assert after.getpixel((0,0))[3]==0 or after.getpixel((255,255))[3]==0
    bounds=after.getchannel("A").getbbox()
    assert bounds and (bounds[2]-bounds[0])<=16 and (bounds[3]-bounds[1])<=16, (row["class"],bounds)
    assert rgba_equal(composite([layer],z,x,y),wms([layer],bbox)),row["class"]
    # Previous Soviet palette's plain dot from the same existing feature.
    prior=copy.deepcopy(d);old=next(n for n in prior["nodes"] if n["id"]==layer)["style"]
    old.update(civil_symbols=False,civil_symbols_historical=False,civil_symbols_monochrome=False,point=[40/255,37/255,31/255,1],radius=1.65,point_outline={"color":[250/255,248/255,235/255,1],"width":.65})
    if layer=="trees":
        old.update(point=[112/255,154/255,80/255,.88],radius=1.45);old.pop("point_outline",None)
    js(P,"PUT",prior);before=tile(layer,z,x,y)
    assert before.size==after.size and before.tobytes()!=after.tobytes(),row["class"]
    # Use same crop and neutral dark backdrop so the thin white halo is
    # visible; original PNGs remain unmodified as evidence.
    a=out/(row["class"]+"-actual-symbol.png");after.save(a)
    before.save(out/(row["class"]+"-before-dot.png"))
    left=max(0,bounds[0]-5);top=max(0,bounds[1]-5);right=min(256,bounds[2]+5);bottom=min(256,bounds[3]+5)
    crop=(left,top,right,bottom)
    def zoom(im):
        q=im.crop(crop);background=Image.new("RGBA",q.size,(44,41,38,255));background.alpha_composite(q)
        return background.resize((128,128),Image.Resampling.NEAREST)
    pairs.append((row["class"],zoom(before),zoom(after)))
    summary.update(ink_pixels=black,white_halo_pixels=halo,silhouette_size=[bounds[2]-bounds[0],bounds[3]-bounds[1]],exact_wms_xyz=True,file=a.name,sha256=hashlib.sha256(a.read_bytes()).hexdigest());evidence.append(summary)
assert len(pairs)>=3,("actual civilian marker classes present",evidence)
cols=3;rows=math.ceil(len(pairs)/cols)
sheet=Image.new("RGB",(cols*280,rows*160),(245,242,233));draw=ImageDraw.Draw(sheet)
for i,(title,before,after) in enumerate(pairs):
    x=(i%cols)*280;y=(i//cols)*160;sheet.paste(before.convert("RGB"),(x+8,y+18));sheet.paste(after.convert("RGB"),(x+144,y+18))
    draw.text((x+8,y+3),title,fill=(30,30,30));draw.text((x+8,y+146),"prior dot paint",fill=(30,30,30));draw.text((x+144,y+146),"actual mark",fill=(30,30,30))
sheet.save(out/"historical-point-symbols-comparison.png")
(out/"historical-point-evidence.json").write_text(json.dumps({"classes":evidence,"note":"Actual imported tagged nodes; absent classes untouched. Magnified silhouettes shown over neutral dark backdrop. Before is prior Soviet dot paint on the same row (local/detail layers were disabled by default). Exact native shared WMS parity."},indent=2))
assert {k:js("/api/projects/"+k)["active"] for k in originals}==originals
print("HISTORICAL POINT REAL PASS:",len(pairs),"actual distinct civilian class renders, transparent margins, white alpha silhouette, exact WMS/XYZ; absent classes counted, existing projects unchanged.")

if gate:gate.verify_no_direct()
