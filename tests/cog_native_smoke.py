"""Actual GDAL CLI + native project COG API, pixel/overview parity and cancellation.
Run /usr/bin/python3 tests/cog_native_smoke.py target/debug/rustmap-cog [target/debug/map-tile-render-gpu].
"""
import hashlib, json, os, pathlib, random, socket, subprocess, sys, tempfile, time
import urllib.request, urllib.error, urllib.parse
import numpy as np
from osgeo import gdal, osr
gdal.UseExceptions()
ROOT=pathlib.Path(__file__).resolve().parents[1]
COG=pathlib.Path(sys.argv[1]).resolve()

def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def create(path,kind,n=2048):
    y,x=np.mgrid[:n,:n]
    if kind=="dem":
        data=[(140+np.sin(x/87.)*35+np.cos(y/93.)*27+y*.11).astype(np.float32)]
        data[0][:44,:83]=-9999
        typ=gdal.GDT_Float32
    elif kind=="categorical":
        data=[((x//81+y//112)%7+1).astype(np.uint16)]
        data[0][:44,:83]=0
        typ=gdal.GDT_UInt16
    else:
        data=[((x//8+y//5)%251).astype(np.uint8),
              ((x//17+y//8)%251).astype(np.uint8),
              ((x//14+y//19)%251).astype(np.uint8)]
        typ=gdal.GDT_Byte
    ds=gdal.GetDriverByName("GTiff").Create(str(path),n,n,len(data),typ,options=["COMPRESS=NONE"])
    ds.SetGeoTransform((450000,10,0,6100000,0,-10))
    crs=osr.SpatialReference();crs.ImportFromEPSG(32637);ds.SetSpatialRef(crs)
    for i,arr in enumerate(data):
        band=ds.GetRasterBand(i+1);band.WriteArray(arr)
        if kind=="dem":band.SetNoDataValue(-9999)
        elif kind=="categorical":band.SetNoDataValue(0)
        elif len(data)==3:band.SetColorInterpretation([gdal.GCI_RedBand,gdal.GCI_GreenBand,gdal.GCI_BlueBand][i])
    # Explicit internal dataset mask for imagery, not an external sidecar.
    if kind=="imagery":
        gdal.SetConfigOption("GDAL_TIFF_INTERNAL_MASK","YES")
        ds.CreateMaskBand(gdal.GMF_PER_DATASET)
        mask=np.full((n,n),255,dtype=np.uint8);mask[:44,:83]=0
        ds.GetRasterBand(1).GetMaskBand().WriteArray(mask)
    ds=None
    return data

def verify(src,out,kind,expected):
    a,b=gdal.Open(str(src)),gdal.Open(str(out))
    assert b.GetMetadataItem("LAYOUT","IMAGE_STRUCTURE")=="COG"
    assert a.GetGeoTransform()==b.GetGeoTransform() and a.GetSpatialRef().IsSame(b.GetSpatialRef())
    assert a.RasterXSize==b.RasterXSize and a.RasterYSize==b.RasterYSize and a.RasterCount==b.RasterCount
    for i,arr in enumerate(expected,1):
        l,r=a.GetRasterBand(i),b.GetRasterBand(i)
        assert r.DataType==l.DataType and r.GetNoDataValue()==l.GetNoDataValue()
        assert r.GetBlockSize()==[256,256]
        assert np.array_equal(r.ReadAsArray(),arr)
        assert np.array_equal(l.GetMaskBand().ReadAsArray(),r.GetMaskBand().ReadAsArray())
        assert r.GetOverviewCount()>=2
    # COG builds each 2x level from the previous overview. Compare against
    # independent in-memory GDAL resampling of each level including masks.
    # This is not equivalent to direct averaging all base pixels at every
    # scale near nodata; the full-resolution grid remains bit exact.
    prev=gdal.GetDriverByName("MEM").CreateCopy("",a)
    for j in range(min(b.GetRasterBand(1).GetOverviewCount(),3)):
        prev.BuildOverviews("NEAREST" if kind=="categorical" else "AVERAGE",[2])
        r=b.GetRasterBand(1).GetOverview(j)
        nxt=gdal.GetDriverByName("MEM").Create("",r.XSize,r.YSize,a.RasterCount,a.GetRasterBand(1).DataType)
        for i,arr in enumerate(expected,1):
            ref=prev.GetRasterBand(i).GetOverview(0)
            one=b.GetRasterBand(i).GetOverview(j).ReadAsArray();two=ref.ReadAsArray()
            assert np.array_equal(one,two), (kind,i,j,np.max(np.abs(one.astype(float)-two.astype(float))))
            if kind=="categorical":assert set(np.unique(one))<=set(np.unique(arr))
            dst=nxt.GetRasterBand(i);dst.WriteArray(two)
            nd=a.GetRasterBand(i).GetNoDataValue()
            if nd is not None:dst.SetNoDataValue(nd)
        if kind=="imagery":
            nxt.CreateMaskBand(gdal.GMF_PER_DATASET)
            nxt.GetRasterBand(1).GetMaskBand().WriteArray(prev.GetRasterBand(1).GetOverview(0).GetMaskBand().ReadAsArray())
        prev=nxt
    a=None;b=None

def bench(p):
    coords=[(random.Random(i).randrange(0,1792),random.Random(i+781).randrange(0,1792)) for i in range(24)]
    t=time.perf_counter();digest=hashlib.sha256()
    for x,y in coords:
        ds=gdal.Open(str(p))
        digest.update(ds.ReadRaster(x,y,128,128))
        ds=None
    full=(time.perf_counter()-t)*1000
    t=time.perf_counter()
    for _ in range(5):
        ds=gdal.Open(str(p));ds.ReadRaster(0,0,2048,2048,buf_xsize=128,buf_ysize=128);ds=None
    return full,(time.perf_counter()-t)*1000,digest.hexdigest()

def call(base,path,method="GET",body=None,raw=None):
    req=urllib.request.Request(base+path,method=method,data=raw if raw is not None else json.dumps(body).encode() if body is not None else None,headers={"Content-Type":"application/octet-stream" if raw is not None else "application/json"})
    try:
        with urllib.request.urlopen(req,timeout=60) as f:return f.status,f.read()
    except urllib.error.HTTPError as e:return e.code,e.read()

def ok(base,path,method="GET",body=None,raw=None):
    code,data=call(base,path,method,body,raw);assert code==200,(path,code,data[:400]);return json.loads(data)

def api(root,binary,src):
    geom={"type":"FeatureCollection","features":[]}
    (root/"base.geojson").write_text(json.dumps(geom))
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","layers":[{"id":"base","title":"Base","kind":"geojson","path":"base.geojson"}]}))
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    url=f"http://127.0.0.1:{port}"
    env=dict(os.environ,MAP_BIND=f"127.0.0.1:{port}",MAP_CONFIG=str(root/"config.json"),MAP_RENDERER="cpu",MAP_AI_ENABLE="0",MAP_PROJECTS_DIR=str(root/"projects"),MAP_PATTERNS_DIR=str(root/"patterns"))
    env.pop("MAP_WEB_DIST",None)
    if os.environ.get("MAP_COG_WEB_DIST"):env["MAP_WEB_DIST"]=os.environ["MAP_COG_WEB_DIST"]
    proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(150):
            try:
                if call(url,"/healthz")[0]==200:break
            except OSError:pass
            time.sleep(.1)
        else:raise AssertionError("renderer readiness")
        for p in ("a","b"):ok(url,f"/api/projects/{p}","POST",{"title":p,"clone_configured":False})
        item=ok(url,"/api/projects/a/assets/import?name=source.tif","POST",raw=src.read_bytes())
        draft={"title":"COG test","sources":[{"kind":"asset","id":"source","path":item["path"]}],"nodes":[{"kind":"layer","id":"raster","title":"Raster","source_id":"source","style":{}}]}
        ok(url,"/api/projects/a","PUT",draft)
        before=ok(url,"/api/projects/a")["active"]
        assert call(url,"/api/projects/b/assets/cog","POST",{"source_id":"source"})[0]==404
        assert call(url,"/api/projects/a/assets/cog","POST",{"source_id":"../source"})[0]==400
        job=ok(url,"/api/projects/a/assets/cog","POST",{"source_id":"source","options":{"kind":"categorical","block_size":256}})
        endpoint="/api/projects/a/assets/cog/"+job["id"]
        assert call(url,"/api/projects/b/assets/cog/"+job["id"])[0]==404
        for _ in range(200):
            state=ok(url,endpoint)
            if state["state"] in ("complete","failed","cancelled"):break
            time.sleep(.05)
        assert state["state"]=="complete",state
        assert state["result"]["manifest_saved"]
        asset=state["result"]["asset"]
        assert asset["path"]!=item["path"]
        assert ok(url,"/api/projects/a")["active"]==before
        assert len(ok(url,"/api/projects/a/assets")["assets"])==2
        assert sha(root/"projects"/"a"/"assets"/item["path"])==sha(src)
        # Second fresh job cancelled before publication, not just HTTP abort.
        job2=ok(url,"/api/projects/a/assets/cog","POST",{"source_id":"source","options":{"kind":"categorical","block_size":128}})
        ep2="/api/projects/a/assets/cog/"+job2["id"]
        ok(url,ep2,"DELETE")
        for _ in range(200):
            s=ok(url,ep2)
            if s["state"] in ("complete","failed","cancelled"):break
            time.sleep(.03)
        assert s["state"]=="cancelled",s
        assert len(ok(url,"/api/projects/a/assets")["assets"])==2
        print("COG_HTTP_PASS active unchanged, source-scope isolation, actual cancelled job, manifest and new asset")
        # Raw Float32 DEM comes from its own strict metre-based admission
        # rather than relaxing the ordinary Byte imagery upload.
        dem_src=root/"dem-project.tif";create(dem_src,"dem",768);dem_data=ok(url,"/api/projects/b/terrain/dem/import?name=dem.tif&units=metres","POST",raw=dem_src.read_bytes())
        raw_path=dem_data["path"]
        ok(url,"/api/projects/b","PUT",{"title":"DEM source","sources":[{"kind":"asset","id":"dem-source","path":raw_path}],"nodes":[]})
        dj=ok(url,"/api/projects/b/assets/cog","POST",{"source_id":"dem-source","options":{"kind":"dem","block_size":256}})
        for _ in range(240):
            ds=ok(url,"/api/projects/b/assets/cog/"+dj["id"])
            if ds["state"] in ("complete","failed","cancelled"):break
            time.sleep(.05)
        assert ds["state"]=="complete",ds
        optimized=ds["result"]["asset"]["path"]
        assert optimized.startswith("images/dem/") and optimized!=raw_path
        assert sha(root/"projects"/"b"/"assets"/raw_path)==sha(dem_src)
        check=gdal.Open(str(root/"projects"/"b"/"assets"/optimized))
        assert check.GetRasterBand(1).DataType==gdal.GDT_Float32 and check.GetRasterBand(1).GetNoDataValue()==-9999
        check=None
        print("COG_HTTP_DEM_PASS raw DEM namespace, same type/nodata, original retained")
        if os.environ.get("MAP_COG_WEB_DIST"):
            subprocess.run(["node",str(ROOT/"tests/cog_browser_smoke.mjs"),url,os.environ.get("MAP_COG_SHOTS",str(root/"shots"))],check=True)
    finally:
        proc.terminate()
        try:proc.wait(timeout=5)
        except subprocess.TimeoutExpired:proc.kill();proc.wait()

with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d)
    for kind in ("imagery","dem","categorical"):
        src=root/(kind+".tif");out=root/(kind+"-optimized.tif")
        arrays=create(src,kind);original=sha(src)
        elapsed=time.perf_counter()
        result=subprocess.run([str(COG),str(src),str(out),"--kind",kind,"--block-size","256"],capture_output=True,text=True,check=True)
        elapsed=time.perf_counter()-elapsed
        manifest=json.loads(result.stdout);assert manifest["source_sha256"]==sha(src)==original and manifest["result_sha256"]==sha(out)
        assert (root/(kind+"-optimized-cog-manifest.json")).is_file()
        verify(src,out,kind,arrays)
        b0,b1,h0=bench(src);a0,a1,h1=bench(out);assert h0==h1
        print(f"COG_NATIVE {kind} input={src.stat().st_size} output={out.stat().st_size} prepare_s={elapsed:.3f} window_ms={b0:.2f}->{a0:.2f} overview_ms={b1:.2f}->{a1:.2f}",flush=True)
        existing=sha(out)
        assert subprocess.run([str(COG),str(src),str(out)],capture_output=True).returncode!=0 and sha(out)==existing
        assert subprocess.run([str(COG),str(src),str(root/"bad.tif"),"--kind",kind,"--compression","jpeg"],capture_output=True).returncode!=0
    # Explicit unmasked Byte imagery permits JPEG. Lossy is never implicit.
    jpeg_src=root/"byte-unmasked.tif";jpeg_out=root/"explicit-jpeg.tif"
    subprocess.run(["gdal_create","-of","GTiff","-ot","Byte","-outsize","1024","1024","-bands","3","-burn","21","-burn","83","-burn","161","-a_srs","EPSG:4326","-a_ullr","-1","1","1","-1",str(jpeg_src)],check=True)
    subprocess.run([str(COG),str(jpeg_src),str(jpeg_out),"--compression","jpeg"],check=True,stdout=subprocess.DEVNULL)
    j=gdal.Open(str(jpeg_out));assert j.GetMetadataItem("COMPRESSION","IMAGE_STRUCTURE") in ("JPEG","YCbCr JPEG") and j.GetMetadataItem("LAYOUT","IMAGE_STRUCTURE")=="COG";j=None
    # Malicious/non-TIFF inputs and external sidecars are not silently read.
    sidecar=root/"imagery.tif.aux.xml";sidecar.write_text("<PAMDataset/>")
    assert subprocess.run([str(COG),str(root/"imagery.tif"),str(root/"sidecar.tif")],capture_output=True).returncode!=0
    sidecar.unlink()
    if len(sys.argv)>2:
        # Project ordinary raster ingestion supports 1–4 Byte bands; the
        # standalone SDK independently tested UInt16 categorical and Float32 DEM.
        api_src=root/"api-byte-cat.tif"
        byte=gdal.Translate(str(api_src),str(root/"categorical.tif"),outputType=gdal.GDT_Byte);byte=None
        api(root,pathlib.Path(sys.argv[2]).resolve(),api_src)
    print("COG_NATIVE_PASS")
