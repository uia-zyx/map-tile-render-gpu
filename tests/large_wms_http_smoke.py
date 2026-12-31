"""Actual single-image WMS for large/native and projected CRS paths."""
import json,math,sys,urllib.request,urllib.parse,urllib.error,shutil,time,io
from pathlib import Path
from PIL import Image,ImageChops
Image.MAX_IMAGE_PIXELS=120_000_000
base,source,out=sys.argv[1:4]; out=Path(out);out.mkdir(parents=True,exist_ok=True)
from regional_export_scope import regional_export_scope
base,regional_gate=regional_export_scope(base,source)
def obj(path,body=None):
    req=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),headers={"Content-Type":"application/json"})
    with urllib.request.urlopen(req,timeout=60) as r:return json.load(r)
def get(params,output=None):
    url=base+"/wms?"+urllib.parse.urlencode(params)
    with urllib.request.urlopen(url,timeout=1900) as r:
        assert r.headers["Content-Type"]=="image/png"
        if output:
            size=int(r.headers["Content-Length"])
            with open(output,"wb") as f:shutil.copyfileobj(r,f,256*1024)
            assert Path(output).stat().st_size==size
            return Image.open(output)
        return Image.open(io.BytesIO(r.read()))
caps=obj("/wms/capabilities")
assert caps["available"] and caps["max_dim"]==10000 and caps["max_tiles"]==4096
registry=obj("/wms/projections")["projections"]
for family in ("sk42","gsk2011"):
    rows=[p for p in registry if p["family"]==family];assert sorted(p["zone"] for p in rows)==list(range(4,33))
    assert all(p["axis_order"]=="north_east" for p in rows)
    # Real installed projection transforms and area validation for every RF
    # zone. This is projection math only, not a claim of source-data coverage.
    for p in rows:
        a=p["area"];lon=max(a["west"]+.01,min(a["east"]-.01,p["central_meridian"]));lat=(a["south"]+a["north"])/2
        q=obj("/wms/plan",dict(bbox=[lon-.0005,lat-.0005,lon+.0005,lat+.0005],bbox_crs="EPSG:4326",
                              target_crs=p["crs"],width=256,height=256,version="1.3.0",layer_count=1))
        assert q["crs"]==p["crs"] and q["zone"]==p["zone"] and q["axis_order"]=="north_east"
        e0,n0,e1,n1=q["projected_bbox"];assert q["wms_bbox"]==[n0,e0,n1,e1]
        assert q["source_zoom"]<=22 and q["tile_count"]>0
print("Actual PROJ plans all 58 SK42/GSK2011 zones; west-hemisphere zones 31/32 valid",flush=True)
if source!="tula":
    print("Regional source unavailable, no Tula projected image claimed",flush=True);sys.exit(0)
layers={l["id"]:l for l in obj("/layers")}
def active(z):return [k for k,l in layers.items() if l["visible"] and l["min_zoom"]<=z<=l["max_zoom"]]
def params(version,crs,bbox,w,h,ids,shared=True,transparent=True):
    p=dict(SERVICE="WMS",VERSION=version,REQUEST="GetMap",FORMAT="image/png",BBOX=",".join(map(str,bbox)),WIDTH=w,HEIGHT=h,
           LAYERS=",".join(ids),STYLES="",TRANSPARENT="TRUE" if transparent else "FALSE",BGCOLOR="0x0A141E",renderer="cpu")
    p["SRS" if version=="1.1.1" else "CRS"]=crs
    if shared:p.update(DECLUTTER="shared",BUFFER=4,PRIORITIES=",".join(map(str,range(len(ids)))))
    return p
def smoke_plan(crs,bbox,w,h,version="1.3.0",count=1):
    return obj("/wms/plan",dict(bbox=bbox,bbox_crs="EPSG:4326",target_crs=crs,width=w,height=h,version=version,layer_count=count))
def check_meta(im,plan,w,h):
    assert im.size==(w,h) and im.mode=="RGBA"
    m=json.loads(im.info["WMS extent"]);assert m["crs"]==plan["crs"] and m["source_zoom"]==plan["source_zoom"]
    assert all(abs(a-b)<1e-6 for a,b in zip(m["bbox"],plan["projected_bbox"]))
    assert abs(m["scale_denominator"]-plan["scale_denominator"])<1e-5
ids=["paper-background","landuse","forest","water","streams","buildings","minor-roads","secondary-roads","major-roads","places","poi"]
bbox=[37.635,54.195,37.649,54.203]
for crs in ("EPSG:28407","EPSG:20907","EPSG:32637"):
    w,h=1024,1024;plan=smoke_plan(crs,bbox,w,h,count=len(ids))
    im=get(params("1.3.0",crs,plan["wms_bbox"],w,h,ids),out/(crs.replace(":","-")+"-1024.png"))
    check_meta(im,plan,w,h)
    assert im.getcolors(65537) is None or im.getcolors(65537) and len(im.getcolors(65537))>10
    other=get(params("1.1.1",crs,plan["projected_bbox"],w,h,ids))
    assert im.tobytes()==other.tobytes(),crs
    print("Projected WMS axis parity",crs,plan["source_zoom"],plan["tile_count"],flush=True)
    im.close();other.close()
# Actual all-selected native-aligned EPSG:3857 WMS >2048, same central native
# tile as legacy 256×256 path (no change to legacy composition).
O=20037508.342789244;z=17;span=2*O/2**z
cx=int((37.64088+180)/360*2**z);cy=int((1-math.asinh(math.tan(math.radians(54.19825)))/math.pi)/2*2**z)
x,y=cx-4,cy-4
bounds=lambda x,y,nx,ny:[-O+x*span,O-(y+ny)*span,-O+(x+nx)*span,O-y*span]
bb=bounds(x,y,9,8);wide=2304;high=2048;selected=active(z)
assert len(selected)<=32
large=get(params("1.3.0","EPSG:3857",bb,wide,high,selected),out/"mercator-2304x2048.png")
m=json.loads(large.info["WMS extent"]);assert m["source_zoom"]==z and large.size==(wide,high)
ref=get(params("1.3.0","EPSG:3857",bounds(cx,cy,1,1),256,256,selected))
crop=large.crop((4*256,4*256,5*256,5*256))
diff=ImageChops.difference(crop,ref);assert max(v[1] for v in diff.getextrema())<=1,diff.getextrema()
print("Large native aligned WMS/legacy centre parity ±1 component",diff.getextrema(),flush=True)
large.close();ref.close()
# Non-shared path with opaque custom background and transparent vector source.
selected=["buildings"]
large=get(params("1.1.1","EPSG:3857",bb,wide,high,selected,False,False),out/"mercator-2304-background.png")
ref=get(params("1.1.1","EPSG:3857",bounds(cx,cy,1,1),256,256,selected,False,False))
crop=large.crop((4*256,4*256,5*256,5*256));diff=ImageChops.difference(crop,ref)
assert max(v[1] for v in diff.getextrema())<=1 and large.getchannel("A").getextrema()==(255,255)
assert (10,20,30,255) in crop.getdata();print("WMS 1.1.1 custom background parity",diff.getextrema(),flush=True)
large.close();ref.close()
# One genuine 10000x10000 projected GSK-2011 image at adequate native zoom.
# Small geographical extent makes this a detailed civil city sample, not
# artificial enlargement of a low-resolution screenshot.
plan=smoke_plan("EPSG:20907",bbox,10000,10000,count=len(ids))
print("REAL 10K projected WMS plan",json.dumps(plan),flush=True);t=time.monotonic()
path=out/"gsk2011-tula-wms-10000.png";im=get(params("1.3.0",plan["crs"],plan["wms_bbox"],10000,10000,ids),path)
check_meta(im,plan,10000,10000)
crop=im.crop((4600,4600,5400,5400));assert len(crop.resize((256,256)).getcolors(65537))>10
crop.save(out/"gsk2011-tula-wms-native-crop.png");im.thumbnail((1600,1600),Image.Resampling.LANCZOS);im.save(out/"gsk2011-tula-wms-preview.png");im.close()
print("REAL WMS full PNG",path.stat().st_size,"bytes",time.monotonic()-t,"seconds",flush=True)
# Strict zone rejection, unsupported CRS/oversize error. OGC XML for GetMap.
try:smoke_plan("EPSG:28407",[41.99,54.20,42.01,54.21],1024,1024)
except urllib.error.HTTPError as e:assert e.code==400
else:raise AssertionError("cross-zone projected extent accepted")
for bad in (dict(params("1.3.0","EPSG:4326",bb,256,256,ids)),params("1.3.0","EPSG:3857",bb,10001,2048,ids)):
    try:get(bad)
    except urllib.error.HTTPError as e:assert e.code==400 and b"ServiceException" in e.read()
    else:raise AssertionError("invalid WMS accepted")

if regional_gate is not None:
    regional_gate.verify_no_direct()
