"""Native GDAL source cache: exact tile PNG, raw DEM reused after lighting edits, restart and source revision."""
import contextlib, io, json, math, os, pathlib, socket, subprocess, sys, tempfile, time, urllib.request, urllib.parse
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve()
repo=pathlib.Path(__file__).resolve().parents[1]
z=14;n=1<<z;x=int((37.6+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(55.7)))/math.pi)*n/2)
o=20037508.342789244;s=2*o/n;a=-o+x*s;d=o-y*s
def get(base,path,body=None,method=None):
 req=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={"Content-Type":"application/json"})
 with urllib.request.urlopen(req,timeout=60) as response:return response.read()
def stats(b):return json.loads(get(b,"/healthz"))["raster_source_cache"]
def rgba(data):return Image.open(io.BytesIO(data)).convert("RGBA").tobytes()
@contextlib.contextmanager
def run(root,enabled=True):
 with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
 env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
 env.update(MAP_CONFIG=str(root/"config.json"),MAP_RENDERER="cpu",MAP_BIND=f"127.0.0.1:{port}",MAP_PROJECTS_DIR=str(root/"projects"),MAP_PATTERNS_DIR=str(root/"patterns"))
 if enabled:env.update(MAP_RASTER_SOURCE_CACHE_DIR=str(root/"cache"),MAP_RASTER_SOURCE_CACHE_EPOCH="fixture-v1",MAP_RASTER_SOURCE_CACHE_TTL_SECS="600")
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
 with run(r,False) as b:reference=[rgba(get(b,tile(i))) for i in ("north","south")]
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
