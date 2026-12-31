"""Actual regional renderer sheet API; source provenance verified by CI."""
import json, math, sys, urllib.request, urllib.error, shutil, time, os, itertools
from pathlib import Path
from PIL import Image
base,source,out=sys.argv[1:4]; out=Path(out);out.mkdir(parents=True,exist_ok=True)
from regional_export_scope import regional_export_scope
base,regional_gate=regional_export_scope(base,source)
Image.MAX_IMAGE_PIXELS=120_000_000  # server cap 100M
def query(path, body=None, timeout=30):
    r=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),headers={"Content-Type":"application/json"})
    try:
        return urllib.request.urlopen(r,timeout=timeout)
    except urllib.error.HTTPError as e:
        print(path,e.code,e.read().decode(errors="replace")[:600],flush=True);raise
def obj(path,body=None):
    with query(path,body) as r:return json.load(r)
caps=obj("/exports/sheets/capabilities")
assert caps["available"] and caps["max_pixels"]==10000 and caps["max_active_layers"]==32
layers=[l["id"] for l in obj("/layers") if l["visible"]]
health=obj("/healthz")
assert "OpenStreetMap" in health["attribution"]
tula=source=="tula"
center=[37.6408828308,54.1982493992] if tula else [7.4245,43.7384]
# A fallback diagnostic must not masquerade as the regional sheets.
matrix=os.environ.get("SHEET_MATRIX")=="1"
if tula and matrix:
    templates=[(t,sc,2000,300) for sc in (25000,50000,100000,200000) for t in ("soviet","european","american")]
else:
    templates=[("soviet",50000,3000,300),("european",50000,3000,300),("american",24000,10000,300)] if tula else [("european",25000,1800,150)]
for template,scale,pixels,dpi in templates:
    req=dict(template=template,center=center,pixels=pixels,scale=scale,dpi=dpi,layers=layers,
             title=("Тульская область • гражданский лист" if template=="soviet" else "Tula region • civilian map sheet") if tula else "Synthetic diagnostic · not Tula",
             renderer="cpu",priorities=list(range(len(layers))),buffer=4,order="civil")
    plan=obj("/exports/sheets/plan",req)
    assert plan["template"]==template and plan["pixels"]==pixels and plan["scale"]==scale and plan["requested_dpi"]==dpi
    actual_dpi=plan["dpi"];assert 36<=actual_dpi<=dpi
    assert 0<plan["tile_count"]<=caps["max_tiles"] and len(plan["render_layers"])<=32
    mx,my,w,h=plan["map_rect"]; x0,y0,x1,y1=plan["projected_bbox"]
    assert abs((x1-x0)-w*scale*.0254/actual_dpi)<1e-5 and abs((y1-y0)-h*scale*.0254/actual_dpi)<1e-5
    assert abs((x1-x0)/(y1-y0)-w/h)<1e-9 and 0<mx<mx+w<pixels and 0<my<my+h<pixels
    if tula:
        assert plan["crs"]==("EPSG:28407" if template=="soviet" else "EPSG:32637")
        if template=="soviet":
            indexes={25000:"N-37-64-А-г",50000:"N-37-64-А",100000:"N-37-64",200000:"N-37-XIV"}
            assert plan["series"]=="sk42_indexed" and plan["sheet_index"]==indexes[scale]
            bb=plan["geographic_bounds"];assert bb==plan["quad"]
            expected={25000:(.125,5/60),50000:(.25,10/60),100000:(.5,20/60),200000:(1,40/60)}[scale]
            assert abs(bb[2]-bb[0]-expected[0])<1e-8 and abs(bb[3]-bb[1]-expected[1])<1e-8
        elif template=="american":
            if scale in (24000,25000):assert plan["quad"]==[37.625,54.125,37.75,54.25] and plan["series"]=="us_7_5" and w<h
            elif scale==100000:assert plan["quad"]==[37,54,38,54.5] and plan["series"]=="us_30_60"
            else:assert plan["quad"] is None and plan["series"]=="custom_metric" and "Custom metric" in plan["warning"]
        else:assert plan["series"]=="custom_metric" and plan["quad"] is None
    ids=plan["render_layers"]
    if "water" in ids and "forest" in ids:assert ids.index("forest")<ids.index("water")
    if "water" in ids and "buildings" in ids:assert ids.index("water")<ids.index("buildings")
    print("SHEET PLAN",json.dumps(plan,ensure_ascii=False),flush=True)
    name=f"{source}-sheet-{template}-1-{scale}-{pixels}"
    (out/(name+".json")).write_text(json.dumps(plan,ensure_ascii=False,indent=2))
    t=time.monotonic()
    with query("/exports/sheets",req,timeout=1900) as response:
        assert response.headers["Content-Type"]=="image/png"
        size=int(response.headers["Content-Length"])
        assert 0<size<350*1024*1024
        with open(out/(name+".png"),"wb") as f:shutil.copyfileobj(response,f,256*1024)
    assert (out/(name+".png")).stat().st_size==size
    with Image.open(out/(name+".png")) as im:
        assert im.size==(pixels,pixels) and im.mode=="RGB"
        assert abs(im.info["dpi"][0]-actual_dpi)<.1
        meta=json.loads(im.info["Map sheet"])
        assert meta["crs"]==plan["crs"] and meta["projected_bbox"]==plan["projected_bbox"]
        assert meta["attribution"]==health["attribution"] and meta["legend_layers"]==plan["legend_layers"]
        boxes=meta["layout_text_boxes"];assert len(boxes)>20
        assert all(not(a[0]<b[2] and a[2]>b[0] and a[1]<b[3] and a[3]>b[1]) for a,b in itertools.combinations(boxes,2))
        # Real map pixels and white paper: no external screenshot/background.
        assert im.getpixel((0,0))==(255,255,255)
        crop=im.crop((mx+w//3,my+h//3,mx+2*w//3,my+2*h//3))
        colors=crop.resize((256,256)).getcolors(65537)
        assert colors and len(colors)>10 and any(max(c)-min(c)>15 for _,c in colors)
        del crop
        # Native pixels of selected map/label area and frame (no upscale).
        cx,cy=mx+w//2,my+h//2
        im.crop((cx-400,cy-300,cx+400,cy+300)).save(out/(name+"-native-map-crop.png"))
        im.crop((pixels//2-400,0,pixels//2+400,min(my,500))).save(out/(name+"-native-header-crop.png"))
        im.thumbnail((1600,1600),Image.Resampling.LANCZOS)
        im.save(out/(name+"-preview.png"))
    print(f"FULL PNG {name} {pixels}x{pixels}, {size} bytes, {time.monotonic()-t:.1f}s",flush=True)
for invalid in (dict(template="american",scale=12345,pixels=10000),dict(template="american",scale=24000,pixels=1000),dict(template="european",scale=50000,pixels=10001)):
    try:obj("/exports/sheets/plan",dict(center=center,dpi=96,layers=layers,renderer="cpu",**invalid))
    except urllib.error.HTTPError as e:assert e.code==400
    else:raise AssertionError("invalid sheet plan accepted")

if regional_gate is not None:
    regional_gate.verify_no_direct()
