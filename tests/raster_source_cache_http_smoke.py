"""Native GDAL source cache: exact tile PNG, raw DEM reused after lighting edits, restart and source revision."""
import concurrent.futures, contextlib, io, json, math, os, pathlib, shlex, shutil, socket, subprocess, sys, tempfile, threading, time, urllib.request, urllib.parse, urllib.error, zipfile
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve()
repo=pathlib.Path(__file__).resolve().parents[1]
z=14;n=1<<z;x=int((37.6+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(55.7)))/math.pi)*n/2)
o=20037508.342789244;s=2*o/n;a=-o+x*s;d=o-y*s
def get(base,path,body=None,method=None):
 req=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={"Content-Type":"application/json"})
 with urllib.request.urlopen(req,timeout=60) as response:return response.read()
def saved_composite(b,layer):
 req=urllib.request.Request(b+f"/composite/{z}/{x}/{y}.png?"+urllib.parse.urlencode({"layers":layer,"renderer":"cpu"}))
 with urllib.request.urlopen(req,timeout=60) as response:
  return response.headers.get("X-Map-Cache"),rgba(response.read())
def stats(b):return json.loads(get(b,"/healthz"))["raster_source_cache"]
def rgba(data):return Image.open(io.BytesIO(data)).convert("RGBA").tobytes()
@contextlib.contextmanager
def run(root,enabled=True,**extra):
 with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
 env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
 env.update(MAP_CONFIG=str(root/"config.json"),MAP_RENDERER="cpu",MAP_BIND=f"127.0.0.1:{port}",MAP_PROJECTS_DIR=str(root/"projects"),MAP_PATTERNS_DIR=str(root/"patterns"))
 if enabled:env.update(MAP_RASTER_SOURCE_CACHE_DIR=str(root/"cache"),MAP_RASTER_SOURCE_CACHE_EPOCH="fixture-v1",MAP_RASTER_SOURCE_CACHE_TTL_SECS="600")
 env.update(extra)
 proc=subprocess.Popen([str(binary)],cwd=repo,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
 base=f"http://127.0.0.1:{port}"
 try:
  for _ in range(150):
   try:get(base,"/healthz");break
   except OSError:time.sleep(.1)
   assert proc.poll() is None
  else:raise AssertionError("startup")
  yield base
 finally:
  proc.terminate();proc.wait(timeout=10)
def dem(root,reverse=False):
 im=Image.new("L",(64,64));im.putdata([200-(i%64)*2 if reverse else (i%64)*2 for i in range(4096)])
 im.save(root/"fixture.png")
 subprocess.run(["gdal_translate","-q","-of","COG","-ot","Float32","-a_srs","EPSG:3857","-a_ullr",str(a-s),str(d+s),str(a+2*s),str(d-2*s),str(root/"fixture.png"),str(root/"new.tif")],check=True)
 os.replace(root/"new.tif",root/"data"/"dem.tif")
regular={"mode":"regular","algorithm":"horn","azimuth":90,"altitude":30,"z_factor":1,"scale":1,"compute_edges":True}
with tempfile.TemporaryDirectory() as work:
 r=pathlib.Path(work);(r/"data").mkdir();dem(r)
 cfg={"renderer":"cpu","layers":[{"id":"north","title":"North","kind":"hillshade","path":"data/dem.tif","hillshade":regular},{"id":"south","title":"South","kind":"hillshade","path":"data/dem.tif","hillshade":{**regular,"azimuth":270}}]}
 (r/"config.json").write_text(json.dumps(cfg))
 tile=lambda layer:f"/tiles/{layer}/{z}/{x}/{y}.png?renderer=cpu"
 with run(r,False,MAP_RASTER_SOURCE_CACHE_DIR="") as b:
  assert not stats(b)["enabled"]
  reference=[rgba(get(b,tile(i))) for i in ("north","south")]
 assert reference[0]!=reference[1]
 with run(r) as b:
  assert stats(b)["enabled"]
  assert rgba(get(b,tile("north")))==reference[0]; a0=stats(b);assert a0["warps_started"]==1 and a0["derivations_started"]==1,a0
  assert rgba(get(b,tile("south")))==reference[1]; a1=stats(b);assert a1["warps_started"]==1 and a1["derivations_started"]==2 and a1["ram_hits"]>=1,a1
  assert rgba(get(b,tile("north")))==reference[0]; a2=stats(b);assert a2["warps_started"]==1 and a2["derivations_started"]==2,a2
 with run(r) as b:
  assert rgba(get(b,tile("north")))==reference[0]; a3=stats(b);assert a3["disk_hits"]>=1 and a3["warps_started"]==0 and a3["derivations_started"]==0,a3
  dem(r,True)
  assert rgba(get(b,tile("north")))!=reference[0];a4=stats(b);assert a4["warps_started"]==1,a4
  get(b,f"/composite/{z}/{x}/{y}.png",{"layers":[{"id":"north"}],"renderer":"cpu","fresh":True,"recover_sources":True})
  assert stats(b)["warps_started"]==2,stats(b)
 print("RASTER SOURCE CACHE PASS: GDAL cold warp, lighting edit reuses raw DEM, restart disk hit, source change and fresh recompute")

# RGB is independently warped, not treated as elevation. Two configured
# aliases of one physical source must share a source window and opacity edits
# must change the composed image without requesting a new warp.
def imagery(root,color):
 Image.new("RGB",(64,64),color).save(root/"rgb-fixture.png")
 subprocess.run(["gdal_translate","-q","-of","COG","-a_srs","EPSG:3857","-a_ullr",str(a-s),str(d+s),str(a+2*s),str(d-2*s),str(root/"rgb-fixture.png"),str(root/"new-rgb.tif")],check=True)
 os.replace(root/"new-rgb.tif",root/"data"/"image.tif")
def managed(root):
 return [p for p in (root/"cache").glob("*.bin") if len(p.name)==68 and all(c in "0123456789abcdef" for c in p.stem)]
def composite(b,opacity):
 return rgba(get(b,f"/composite/{z}/{x}/{y}.png",{"layers":[{"id":"image","opacity":opacity}],"renderer":"cpu"}))
def tile_at(layer,xx=x):
 return f"/tiles/{layer}/{z}/{xx}/{y}.png?renderer=cpu"
def check_wms_zip(b,layer):
 left,right=[Image.open(io.BytesIO(get(b,tile_at(layer,xx)))).convert("RGBA") for xx in (x,x+1)]
 q=urllib.parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX=f"{a},{d-s},{a+2*s},{d}",WIDTH=512,HEIGHT=256,LAYERS=layer,STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",renderer="cpu"))
 image=Image.open(io.BytesIO(get(b,"/wms?"+q))).convert("RGBA")
 assert image.crop((0,0,256,256)).tobytes()==left.tobytes()
 assert image.crop((256,0,512,256)).tobytes()==right.tobytes()
 raw=get(b,"/exports/xyz",{"zoom":z,"tile_range":{"x_min":x,"x_max":x+1,"y_min":y,"y_max":y},"layers":[{"id":layer}],"renderer":"cpu"})
 with zipfile.ZipFile(io.BytesIO(raw)) as archive:
  assert archive.testzip() is None
  manifest=json.loads(archive.read("manifest.json"));assert manifest["complete"] and manifest["written_tiles"]==2
  for xx,im in zip((x,x+1),(left,right)):
   assert rgba(archive.read(f"{layer}/{z}/{xx}/{y}.png"))==im.tobytes()
def setup_rgb(root):
 (root/"data").mkdir()
 imagery(root,(30,90,220));dem(root)
 (root/"vector.geojson").write_text(json.dumps({"type":"FeatureCollection","features":[]}))
 cfg={"renderer":"cpu","layers":[{"id":"image","title":"Photo","kind":"raster","path":"data/image.tif"},{"id":"image_alias","title":"Photo alias","kind":"raster","path":"data/image.tif"},{"id":"shade","title":"Shade","kind":"hillshade","path":"data/dem.tif","hillshade":regular},{"id":"vector","title":"Independent vector","kind":"geojson","path":"vector.geojson"}]}
 (root/"config.json").write_text(json.dumps(cfg))
with tempfile.TemporaryDirectory() as work:
 r=pathlib.Path(work);setup_rgb(r)
 with run(r,False) as b:
  image_reference=rgba(get(b,tile_at("image")))
  shade_reference=rgba(get(b,tile_at("shade")))
  opacity_reference=[composite(b,opacity) for opacity in (1,.4)]
 assert opacity_reference[0]!=opacity_reference[1]
 with run(r) as b:
  # Two simultaneous aliases share exactly one GDAL raw warp and one derive.
  barrier=threading.Barrier(2)
  def request(layer):
   barrier.wait(timeout=5)
   return rgba(get(b,tile_at(layer)))
  with concurrent.futures.ThreadPoolExecutor(2) as pool:
   results=[pool.submit(request,id) for id in ("image","image_alias")]
   assert [f.result(timeout=65) for f in results]==[image_reference,image_reference]
  before=stats(b);assert before["warps_started"]==1 and before["derivations_started"]==1,before
  assert [composite(b,opacity) for opacity in (1,.4)]==opacity_reference
  # Source-cache admission must not disable unrelated vector PNG cache.
  v1,vp1=saved_composite(b,"vector");v2,vp2=saved_composite(b,"vector")
  assert v1=="MISS" and v2=="HIT" and vp1==vp2,(v1,v2)
  # Raster-bearing saved composites bypass their unversioned PNG cache,
  # but continue hitting the independent raw/derived source cache.
  im1,ip1=saved_composite(b,"image");im2,ip2=saved_composite(b,"image")
  assert im1=="MISS" and im2=="MISS" and ip1==ip2==image_reference
  after=stats(b);assert after["warps_started"]==1 and after["derivations_started"]==1,after
  assert rgba(get(b,tile_at("shade")))==shade_reference
  check_wms_zip(b,"image");check_wms_zip(b,"shade")
  # Source change must win without rebuilding the renderer or clearing cache.
  imagery(r,(210,40,25))
  changed=rgba(get(b,tile_at("image")));assert changed!=image_reference
  assert saved_composite(b,"image")==("MISS",changed)
  assert saved_composite(b,"vector")==("HIT",vp1)
  assert rgba(get(b,tile_at("image_alias")))==changed
  assert rgba(get(b,tile_at("shade")))==shade_reference
  s0=stats(b)
  assert s0["disk_bytes"]==sum(p.stat().st_size for p in managed(r))
 # Corrupt each managed file WITHOUT changing its size: checksum, not a
 # convenient parse/size error, must reject both the source and derived bytes.
 files=managed(r);assert files
 for p in files:
  data=bytearray(p.read_bytes());assert len(data)>32;data[32]^=0xff;p.write_bytes(data)
 with run(r) as b:
  assert rgba(get(b,tile_at("image")))==changed
  s1=stats(b);assert s1["disk_hits"]==0 and s1["warps_started"]==1 and s1["derivations_started"]==1,s1
  assert rgba(get(b,tile_at("shade")))==shade_reference
  s2=stats(b);assert s2["disk_hits"]==0 and s2["warps_started"]==2 and s2["derivations_started"]==2,s2
 # Controlled insertion-time expiry: no sleep/timing race or wall-clock
 # assumptions. Restart scans and removes every deliberately aged entry.
 for p in managed(r):os.utime(p,(time.time()-720,time.time()-720))
 with run(r) as b:
  s3=stats(b);assert s3["entries"]==0 and s3["disk_bytes"]==0,s3
  assert rgba(get(b,tile_at("image")))==changed
  s4=stats(b);assert s4["warps_started"]==1 and s4["disk_hits"]==0,s4
 print("RASTER SOURCE CACHE EXTENDED PASS: RGB alias coalescing, opacity parity, cache-on WMS/ZIP pixels, source replacement, checksum rejection, controlled TTL expiry")

# Reproduce an old window write racing source replacement. Pause the *first*
# completed real GDAL warp before the server may read its old TIFF, replace
# the source, complete a new-revision request, then release the old request.
# The stale one must fail instead of publishing under either key.
with tempfile.TemporaryDirectory() as work:
 r=pathlib.Path(work);setup_rgb(r);(r/"bin").mkdir();gate=r/"gate";gate.mkdir()
 real=shutil.which("gdalwarp");assert real
 shim=r/"bin"/"gdalwarp"
 shim.write_text("#!/bin/sh\nset -eu\n"+shlex.quote(real)+' "$@"\n'+
  "if mkdir "+shlex.quote(str(gate/"claimed"))+" 2>/dev/null; then\n"+
  "  touch "+shlex.quote(str(gate/"ready"))+"\n"+
  "  i=0; while [ ! -f "+shlex.quote(str(gate/"release"))+" ]; do i=$((i+1)); [ $i -lt 200 ] || exit 99; sleep .1; done\nfi\n")
 shim.chmod(0o755)
 with run(r,PATH=str(r/"bin")+os.pathsep+os.environ["PATH"]) as b:
  with concurrent.futures.ThreadPoolExecutor(1) as pool:
   old=pool.submit(get,b,tile_at("image"))
   try:
    for _ in range(100):
     if (gate/"ready").exists():break
     assert not old.done(),"old render failed before native warp gate"
     time.sleep(.05)
    else:raise AssertionError("GDAL warp gate timeout")
    imagery(r,(230,55,7))
    new=rgba(get(b,tile_at("image")))
    assert Image.frombytes("RGBA",(256,256),new).getpixel((128,128))==(230,55,7,255)
   finally:(gate/"release").touch()
   try:old.result(timeout=40)
   except urllib.error.HTTPError as error:assert error.code>=400,error.code
   else:raise AssertionError("stale render returned success")
   before=stats(b);assert before["warps_started"]==2 and before["entries"]==2,before
   assert rgba(get(b,tile_at("image")))==new
   after=stats(b);assert after["warps_started"]==2,after
 print("RASTER SOURCE CACHE FENCE PASS: old native warp rejected after new source revision completes; next read remains new without recompute")

# The existing real PostGIS CI fixture also supplies an independent parent
# block. Both source caches may be enabled together; raster replacement and
# paint edits cannot invalidate the DB block or be hidden by old final PNGs.
if os.environ.get("MAP_TILE_TEST_POSTGIS_DSN"):
 with tempfile.TemporaryDirectory() as work:
  r=pathlib.Path(work);setup_rgb(r)
  config=json.loads((r/"config.json").read_text())
  red={"point":[1,0,0,1],"radius":8,"generalize":False}
  config["layers"].append({"id":"points","title":"Real PostGIS fixture","kind":"postgis","dsn_env":"MAP_TILE_TEST_POSTGIS_DSN","table":"map_tile_test.places","geometry_column":"geom","style":red})
  (r/"config.json").write_text(json.dumps(config))
  opts=dict(MAP_TILE_TEST_POSTGIS_DSN=os.environ["MAP_TILE_TEST_POSTGIS_DSN"],
            MAP_POSTGIS_QUERY_CACHE_TTL_SECS="0",MAP_POSTGIS_QUERY_CACHE_EPOCH="fixture-mixed-1",
            MAP_POSTGIS_PARENT_ZOOM="14",MAP_POSTGIS_PARENT_MAX_ZOOM="20",MAP_POSTGIS_PARENT_TTL_SECS="600",
            MAP_POSTGIS_PARENT_DISK_DIR=str(r/"parent-cache"),MAP_POSTGIS_PARENT_DISK_MAX_MIB="16")
  def pg(b):return json.loads(get(b,"/healthz"))["postgis_query_cache"]["parent"]
  def mix(b):return saved_composite(b,"image,points")
  with run(r,**opts) as b:
   header,first=mix(b);assert header=="MISS"
   a0,p0=stats(b),pg(b)
   assert a0["warps_started"]==1 and p0["loads_started"]==1 and p0["disk"]["entries"]==1,(a0,p0)
   assert mix(b)==("MISS",first)
   assert stats(b)["warps_started"]==1 and pg(b)["loads_started"]==1
   imagery(r,(210,40,25))
   header,changed=mix(b);assert header=="MISS" and changed!=first
   assert stats(b)["warps_started"]==2 and pg(b)["loads_started"]==1
   green={**red,"point":[0,1,0,1]}
   painted=rgba(get(b,f"/composite/{z}/{x}/{y}.png",{"layers":[{"id":"image"},{"id":"points","style":green}],"renderer":"cpu"}))
   assert painted!=changed and stats(b)["warps_started"]==2 and pg(b)["loads_started"]==1
   assert mix(b)==("MISS",changed)
  with run(r,**opts) as b:
   assert mix(b)==("MISS",changed)
   assert stats(b)["disk_hits"]>=1 and stats(b)["warps_started"]==0,stats(b)
   assert pg(b)["disk"]["hits"]>=1 and pg(b)["loads_started"]==0,pg(b)
  print("RASTER / POSTGIS PARENT CACHE PASS: mixed composition, independent source revisions and draft paint, restart source disk hits")

# Independent raw/derived caches, real GDAL RGB channel selection and numeric
# display stretch, final RGB key, source alpha, WMS and archive parity.
with tempfile.TemporaryDirectory() as work:
 r=pathlib.Path(work);setup_rgb(r);cfg=json.loads((r/"config.json").read_text())
 rgb_style={"bands":[3,2,1],"black":0,"white":255,"gamma":1}
 for name,style in [("swap",rgb_style),("stretch",{**rgb_style,"black":20,"white":220,"gamma":2}),("keyed",{**rgb_style,"transparent_rgb":[220,90,30]}),("badband",{**rgb_style,"bands":[4,2,1]})]:
  cfg["layers"].append({"id":name,"title":name,"kind":"raster","path":"data/image.tif","raster_display":style})
 (r/"config.json").write_text(json.dumps(cfg))
 def center(data):return Image.open(io.BytesIO(data)).convert("RGBA").getpixel((128,128))
 with run(r,False) as b:
  oracle={name:get(b,tile_at(name)) for name in ("image","swap","stretch","keyed")}
  assert center(oracle["image"])==(30,90,220,255),center(oracle["image"])
  assert center(oracle["swap"])==(220,90,30,255),center(oracle["swap"])
  assert center(oracle["stretch"])==(255,151,58,255),center(oracle["stretch"])
  assert center(oracle["keyed"])[3]==0
  outside=get(b,f"/tiles/swap/{z}/{x+20}/{y}.png?renderer=cpu");assert center(outside)[3]==0
 with run(r) as b:
  for name in oracle:assert rgba(get(b,tile_at(name)))==rgba(oracle[name]),name
  status=stats(b);assert status["warps_started"]==1 and status["derivations_started"]==4,status
  check_wms_zip(b,"swap")
  # A new derived style after project activation must reuse the raw window.
  project="/api/projects/raster-style-fixture"
  get(b,project,{"title":"Raster appearance","clone_configured":True},"POST")
  draft=json.loads(get(b,project))["active"]
  selected=next(n for n in draft["nodes"] if n["id"]=="swap")
  selected["raster_display"]={**rgb_style,"bands":[1,1,1]}
  before=stats(b)
  get(b,project,draft,"PUT")
  assert center(get(b,project+tile_at("swap")))==(30,30,30,255)
  after=stats(b);assert after["warps_started"]==before["warps_started"] and after["derivations_started"]==before["derivations_started"]+1,(before,after)
  assert next(n for n in json.loads(get(b,project))["active"]["nodes"] if n["id"]=="swap")["raster_display"]["bands"]==[1,1,1]
  req=urllib.request.Request(b+f"/composite/{z}/{x}/{y}.png",data=json.dumps({"layers":[{"id":"badband"},{"id":"swap"}],"renderer":"cpu","recover_sources":True}).encode(),headers={"Content-Type":"application/json"})
  with urllib.request.urlopen(req,timeout=60) as response:
   assert response.headers.get("X-Map-Partial")=="true" and center(response.read())==(220,90,30,255)
   receipt=response.headers.get("X-Map-Diagnostic")
  report=json.loads(get(b,"/diagnostics/"+receipt));assert report["issues"][0]["code"]=="raster_bands_unavailable",report
 with run(r) as b:
  assert center(get(b,project+tile_at("swap")))==(30,30,30,255)
  assert stats(b)["warps_started"]==0,stats(b)
 print("RASTER APPEARANCE PASS: actual GDAL channels, fixed range/gamma/key, alpha, shared raw warp, WMS/ZIP, project persistence/restart and typed bad-band diagnostic")
