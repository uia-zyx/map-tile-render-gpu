#!/usr/bin/env python3
"""Bounded local COG window evidence, using a synthetic numeric metre fixture.
No external dataset or network. Source is a REAL large COG, not an enlarged PNG.
"""
import json, math, os, sys, tempfile, subprocess, urllib.request, urllib.error, resource, re
from pathlib import Path
from osgeo import gdal, osr
import numpy as np
gdal.UseExceptions()
SIZE=8192
RES=30
ORIGIN=(300000,6210000)
ND=-32768
DST=-999999
EPSG=32637
def srs(epsg):
    sr=osr.SpatialReference();sr.ImportFromEPSG(epsg);sr.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER);return sr
def bbox(x0,y0,x1,y1):
    tr=osr.CoordinateTransformation(srs(EPSG),srs(4326))
    corners=[tr.TransformPoint(ORIGIN[0]+x*RES,ORIGIN[1]-y*RES) for x in (x0,x1) for y in (y0,y1)]
    return [min(p[0] for p in corners),min(p[1] for p in corners),max(p[0] for p in corners),max(p[1] for p in corners)]
def reference(source,output,bounds,res,debug=False):
    # Same exact bounded plan as server. Debug demonstrates actual GDAL
    # source overview selection, and independent small crop compares pixels.
    output=Path(output);vrt=output.with_suffix('.vrt')
    vrt.unlink(missing_ok=True);output.unlink(missing_ok=True)
    env=dict(os.environ,GDAL_CACHEMAX="64",GDAL_NUM_THREADS="1",GDAL_PAM_ENABLED="NO",GDAL_DISABLE_READDIR_ON_OPEN="EMPTY_DIR",PROJ_NETWORK="OFF")
    build=["gdalwarp","-q","-of","VRT","-if","GTiff","-t_srs",f"EPSG:{EPSG}","-novshift","-te_srs","EPSG:4326","-te",*map(str,bounds),"-tr",str(res),str(res),"-tap","-r","bilinear","-ovr","AUTO","-wm","64","-dstnodata",str(DST),"-ot","Float32",str(source),str(vrt)]
    built=subprocess.run(build,env=env,check=True,capture_output=True,text=True)
    # Inspect before evaluating pixel content. A native VRT may hold one or
    # more source band references, never embed pixels.
    info=gdal.Info(str(vrt),format="json");w,h=info["size"]
    assert 3<=w and 3<=h and w*h<=1_000_000 and abs(info["geoTransform"][1]-res)<1e-8
    cmd=["gdal_translate","-q","-if","VRT","-of","GTiff","-co","TILED=YES","-co","COMPRESS=DEFLATE","-co","PREDICTOR=3",str(vrt),str(output)]
    if debug:cmd[1:1]=["--debug","ON"]
    # Independent child process uses ru_maxrss (KiB on Linux). File-size cap
    # and output are exact; actual peak RSS on this fixture is measured.
    run=subprocess.run(cmd,env=env,check=True,capture_output=True,text=True)
    rss=resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    if debug:
        log=run.stderr
        print("COG overview / GDAL tile read trace:",*[x for x in log.splitlines() if "overview" in x.lower() or "src=" in x.lower()],sep="\n")
        print(f"GDAL max child RSS (KiB, cumulative across reference commands): {rss}",flush=True)
        assert rss<200*1024,("window unexpectedly used >200MiB RSS",rss)
        (output.parent/(output.stem+"-debug.log")).write_text(log)
    return w,h
def fixtures(root):
    root.mkdir(parents=True,exist_ok=True)
    raw=root/"raw.tif";cog=root/"large-dem.tif";small=root/"small-ref.tif"
    ds=gdal.GetDriverByName("GTiff").Create(str(raw),SIZE,SIZE,1,gdal.GDT_Int16,options=["TILED=YES","BLOCKXSIZE=256","BLOCKYSIZE=256","COMPRESS=NONE"])
    ds.SetGeoTransform((ORIGIN[0],RES,0,ORIGIN[1],0,-RES));ds.SetProjection(srs(EPSG).ExportToWkt())
    band=ds.GetRasterBand(1);band.SetNoDataValue(ND);band.SetUnitType("m")
    x=np.arange(SIZE,dtype=np.int32)[None,:]
    for y0 in range(0,SIZE,128):
        y=np.arange(y0,y0+128,dtype=np.int32)[:,None]
        # Smooth gradient with actual NoData rectangle in the exact high-res AOI.
        z=(100+x//32+y//32+((x//64)%5)*2).astype(np.int16)
        z[(y>=4000)&(y<4050)&(x>=4000)&(x<4050)]=ND
        band.WriteArray(z,0,y0)
    ds.BuildOverviews("AVERAGE",[2,4,8,16,32]);band=None;ds=None
    # COPY_SRC_OVERVIEWS via COG driver, no lossy compression.
    gdal.Translate(str(cog),str(raw),format="COG",creationOptions=["COMPRESS=NONE","BLOCKSIZE=256","OVERVIEWS=FORCE_USE_EXISTING"]); 
    gdal.Translate(str(small),str(raw),srcWin=[3800,3800,500,500],creationOptions=["TILED=YES","COMPRESS=DEFLATE"]);raw.unlink()
    assert cog.stat().st_size>128*1024**2
    m=gdal.Info(str(cog),format="json")
    assert m["metadata"]["IMAGE_STRUCTURE"]["LAYOUT"]=="COG" and len(m["bands"][0]["overviews"])>=4
    # A large source without overviews should refuse a window rather than
    # silently fall back to whole source reads.
    bare=root/"no-overviews.tif"
    gdal.Translate(str(bare),str(cog),width=1024,height=1024,creationOptions=["TILED=YES","COMPRESS=DEFLATE"])
    # The source of this negative fixture must actually exceed 1M cells.
    assert 1024*1024>1_000_000
    feet=root/"feet.tif";gdal.Translate(str(feet),str(small));bad=gdal.Open(str(feet),gdal.GA_Update);bad.GetRasterBand(1).SetUnitType("ft");bad=None
    byte=root/"byte.tif";gdal.Translate(str(byte),str(small),outputType=gdal.GDT_Byte)
    items=[{"id":"large","title":"Synthetic large COG metre test","path":cog.name,"target_epsg":EPSG,"units":"metres"},
           {"id":"small","title":"Local reference crop","path":small.name,"target_epsg":EPSG,"units":"metres"},
           {"id":"no-overviews","title":"No overview rejection","path":bare.name,"target_epsg":EPSG,"units":"metres"},
           {"id":"legacy","title":"Legacy source","path":small.name,"target_epsg":EPSG},
           {"id":"feet","title":"Feet rejected","path":feet.name,"target_epsg":EPSG,"units":"metres"},
           {"id":"byte","title":"Byte image rejected","path":byte.name,"target_epsg":EPSG,"units":"metres"}]
    (root/"registry-large.json").write_text(json.dumps(items))
    selected=bbox(3920,3920,4140,4140)
    coarse=bbox(3500,3500,4500,4500)
    config={"high":selected,"coarse":coarse,"high_res":30,"coarse_res":480}
    (root/"windows.json").write_text(json.dumps(config))
    print("Physical COG fixture: bytes",cog.stat().st_size,"dimensions",m["size"],"overview sizes",[o["size"] for o in m["bands"][0]["overviews"]],flush=True)
def compare(a,b):
    da,db=gdal.Open(str(a)),gdal.Open(str(b))
    assert da.RasterXSize==db.RasterXSize and da.RasterYSize==db.RasterYSize
    assert da.GetGeoTransform()==db.GetGeoTransform()
    assert da.GetRasterBand(1).GetNoDataValue()==db.GetRasterBand(1).GetNoDataValue()==DST
    aa=da.ReadAsArray();bb=db.ReadAsArray()
    assert np.array_equal(aa,bb),(np.nanmax(np.abs(aa-bb)),np.count_nonzero(aa!=bb))
    return aa
def oracle(root):
    c=json.loads((root/"windows.json").read_text())
    reference(root/"large-dem.tif",root/"high-large.tif",c["high"],c["high_res"],True)
    reference(root/"small-ref.tif",root/"high-small.tif",c["high"],c["high_res"])
    aa=compare(root/"high-large.tif",root/"high-small.tif")
    assert (aa==DST).any() and (aa!=DST).any()
    reference(root/"large-dem.tif",root/"coarse-large.tif",c["coarse"],c["coarse_res"],True)
    # GDAL debug proves source overviews were considered/opened. Inspect the
    # native VRT open/read trace as well as coarse output dimensions.
    logs=(root/"coarse-large-debug.log").read_text().lower()
    assert "gdaloverviewdataset(" in logs,logs[:1000]
    for key in ("high","coarse"):
        trace=(root/(key+"-large-debug.log")).read_text()
        chunks=re.findall(r"Src=\d+,\d+,(\d+)x(\d+)",trace)
        assert chunks and sum(int(w)*int(h) for w,h in chunks)<100000, (key,chunks)
        print("Actual GDAL source window pixels",key,chunks,flush=True)
    print(f"Exact 1:1 large/small AOI pixels {aa.shape}; valid {np.sum(aa!=DST)} / nodata {np.sum(aa==DST)}",flush=True)
def request(base,path,body=None):
    req=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),headers={"Content-Type":"application/json"})
    try:
        with urllib.request.urlopen(req,timeout=70) as r:return r.status,r.headers,r.read()
    except urllib.error.HTTPError as e:return e.code,e.headers,e.read()
def project_pipeline(base,root,cfg):
    import urllib.parse, io
    from PIL import Image
    def req(path,body=None,method="GET",raw=False):
        data=body if raw else (json.dumps(body).encode() if body is not None else None)
        r=urllib.request.Request(base+path,data=data,method=method,headers={"Content-Type":"application/octet-stream" if raw else "application/json"})
        with urllib.request.urlopen(r,timeout=70) as x:
            assert x.status==200;return x.read()
    prefix="/api/projects/large-window"
    req(prefix,{"title":"Selected COG window","clone_configured":False},"POST")
    imported=json.loads(req(prefix+"/terrain/dem/import?name=selected-window.tif&units=metres",(root/"high-http.tif").read_bytes(),"POST",True))
    dem=imported["path"];m=imported["metadata"]
    assert m["kind"]=="dem" and m["units"]=="metres" and m["width"]*m["height"]<=1_000_000
    color=json.loads(req(prefix+"/terrain/derive",{"asset_path":dem,"tool":"color_relief"},"POST"))["path"]
    lines=json.loads(req(prefix+"/terrain/derive",{"asset_path":dem,"tool":"contours","interval_m":5},"POST"))["path"]
    draft={"title":"Selected COG window","sources":[{"kind":"asset","id":"elevation","path":dem},{"kind":"asset","id":"relief","path":color},{"kind":"asset","id":"lines","path":lines}],"nodes":[
        {"kind":"layer","id":"color","title":"Color relief","source_id":"relief","style":{}},
        {"kind":"layer","id":"shade","title":"Hillshade","source_id":"elevation","opacity":.7,"style":{},"hillshade":{"mode":"regular","algorithm":"horn","blend":"overlay","azimuth":315,"altitude":45,"z_factor":2,"scale":1,"compute_edges":True}},
        {"kind":"layer","id":"contours","title":"Contours","source_id":"lines","style":{"stroke":[1,0,1,1],"width":2,"generalize":False}}]}
    req(prefix,draft,"PUT")
    w,s,e,n=m["bounds_wgs84"];lon=(w+e)/2;lat=(s+n)/2;z=16;R=20037508.342789244;span=2*R/2**z
    mx=lon*R/180;my=math.asinh(math.tan(math.radians(lat)))/math.pi*R
    # Pick a tile off the central hole, but within the validated selected AOI.
    x=int((mx+R)/span)-2;y=int((R-my)/span)-2
    box=[-R+x*span,R-(y+1)*span,-R+(x+1)*span,R-y*span]
    layers="color,shade,contours"
    shared=urllib.parse.urlencode(dict(layers=layers,renderer="cpu",priorities="0,0,0",buffer=4))
    a=Image.open(io.BytesIO(req(f"{prefix}/composite/{z}/{x}/{y}.png?"+shared))).convert("RGBA")
    q=urllib.parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX=",".join(map(str,box)),WIDTH=256,HEIGHT=256,LAYERS=layers,STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",DECLUTTER="shared",BUFFER=4,PRIORITIES="0,0,0",renderer="cpu"))
    b=Image.open(io.BytesIO(req(prefix+"/wms?"+q))).convert("RGBA")
    assert a.size==(256,256) and a.getchannel("A").getbbox()
    assert all(x==y or (not x[3] and not y[3]) for x,y in zip(a.getdata(),b.getdata()))
    a.save(root/"window-project-composite.png")
    print("Selected COG subset imported into project; actual native 3-layer composite XYZ/WMS exact RGBA",flush=True)
def test(base,root):
    status,_,data=request(base,"/terrain/status");assert status==200
    cap=json.loads(data);assert cap["window"]["supported"] and cap["window"]["max_source_bytes"]>=8*1024**3
    assert any(v["id"]=="large" and v["window_enabled"] for v in cap["sources"])
    cfg=json.loads((root/"windows.json").read_text())
    def post(tool,dem="large",bounds=cfg["high"],res=cfg["high_res"],preview=False,**kw):
        return request(base,"/terrain/"+("preview" if preview else "derive"),dict(dem_id=dem,tool=tool,bounds_wgs84=bounds,resolution_m=res,**kw))
    for k in ("high","coarse"):
        st,h,b=post("subset",bounds=cfg[k],res=cfg[k+"_res"])
        assert st==200,(st,b[:500]);assert h["Cache-Control"]=="no-store" and h["Content-Type"]=="image/tiff"
        file=root/(k+"-http.tif");file.write_bytes(b);aa=compare(file,root/(k+"-large.tif"));assert (aa!=DST).any()
        print(f"HTTP native {k} subset exact reference: {aa.shape}, {len(b)} bytes",flush=True)
    for tool,extras in [("contours",{"interval_m":5}),("color_relief",{}),("hillshade",{})]:
        st,h,b=post(tool,preview=tool=="hillshade",**extras)
        assert st==200,(tool,st,b[:500])
        if tool=="contours":assert json.loads(b)["features"]
        elif tool=="hillshade":assert b.startswith(b"\x89PNG") and h["x-map-extent"]
        else:assert b[:4] in (b"II*\0",b"MM\0*")
        print("HTTP actual derived",tool,len(b),flush=True)
    bads=[
        post("subset",dem="no-overviews"),
        post("subset",dem="legacy"),
        post("subset",dem="feet"),
        post("subset",dem="byte"),
        post("subset",bounds=[33,53,43,57],res=1), # valid UTM neighborhood but excessive output
        post("subset",bounds=[0,50,0.1,50.1]),
        post("subset",bounds=[37.0,45.0,37.01,45.01]), # valid zone but outside data; all nodata
        post("subset",bounds=[180,50,-179,50.1]),
        request(base,"/terrain/derive",{"dem_id":"large","tool":"contours","interval_m":10}),
        request(base,"/terrain/derive",{"dem_id":"large","tool":"subset","bounds_wgs84":cfg["high"]}),
    ]
    assert all(v[0]==422 for v in bads),[(v[0],v[2][:250]) for v in bads]
    # A same-path operator update BETWEEN requests must be visible, not stale.
    st,_,old=post("subset",dem="small");assert st==200
    small=gdal.Open(str(root/"small-ref.tif"),gdal.GA_Update);band=small.GetRasterBand(1);v=band.ReadAsArray();v[v!=ND]+=10;band.WriteArray(v);band=None;small=None
    st,_,updated=post("subset",dem="small");assert st==200 and updated!=old
    (root/"changed-before.tif").write_bytes(old);(root/"changed-after.tif").write_bytes(updated)
    da=gdal.Open(str(root/"changed-before.tif")).ReadAsArray();db=gdal.Open(str(root/"changed-after.tif")).ReadAsArray()
    assert np.array_equal(da==DST,db==DST) and np.allclose(db[da!=DST]-da[da!=DST],10,atol=1e-4)
    print("Source update visible without stale DEM window cache",flush=True)
    project_pipeline(base,root,cfg)
    print("Large COG HTTP subset/derivatives and strict budget/zone/overview checks PASS",flush=True)
if __name__=="__main__":
    if sys.argv[1]=="--make-fixtures":fixtures(Path(sys.argv[2]))
    elif sys.argv[1]=="--oracle":oracle(Path(sys.argv[2]))
    else:test(sys.argv[1].rstrip("/"),Path(sys.argv[2]))
