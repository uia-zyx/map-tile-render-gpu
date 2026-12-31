"""Actual native 256px RGB raster project PNG through HTTP, disk vs L1.
Commands only run in a disposable local workspace. No user source/database.
"""
import contextlib,hashlib,json,os,pathlib,random,shutil,socket,statistics,subprocess,sys,tempfile,time
from urllib.request import Request,urlopen
BIN=pathlib.Path(sys.argv[1]).resolve();TILE="/api/projects/bench/composite/4/8/8.png?layers=image&renderer=cpu"
def call(b,path,body=None):
 req=Request(b+path,data=None if body is None else json.dumps(body).encode(),headers={"Content-Type":"application/json"})
 with urlopen(req,timeout=60) as res:return res.read(),res.headers
def obj(b,path,body=None):return json.loads(call(b,path,body)[0])
def port():
 with socket.socket() as s:s.bind(("127.0.0.1",0));return s.getsockname()[1]
@contextlib.contextmanager
def renderer(root,l1):
 b=f"http://127.0.0.1:{port()}"
 env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
 env.update(MAP_BIND=b.removeprefix("http://"),MAP_CONFIG=str(root/"config.json"),
 MAP_RENDERER="cpu",MAP_PROJECTS_DIR=str(root/"projects"),MAP_AI_ENABLE="0",
 MAP_DISK_TILE_CACHE_MODE="read-write",MAP_DISK_TILE_CACHE_EPOCH="l1-http-proof",
 MAP_DISK_TILE_CACHE_DIR=str(root/"png-cache"),MAP_DISK_TILE_CACHE_MAX_MIB="16",
 MAP_DISK_TILE_CACHE_TTL_SECS="180",MAP_DISK_TILE_CACHE_L1=str(l1),
 MAP_LOG_LEVEL="warn")
 with (root/"server.log").open("a+") as log:
  p=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=log,stderr=log)
  try:
   for _ in range(160):
    assert p.poll() is None
    try:
     if obj(b,"/healthz")["status"]=="ok":break
    except OSError:pass
    time.sleep(.15)
   else:raise AssertionError("renderer readiness")
   yield b
  except Exception:
   log.seek(0); print(log.read()[-4000:]);raise
  finally:
   p.terminate()
   try:p.wait(timeout=10)
   except subprocess.TimeoutExpired:p.kill();p.wait()
def stats(b):return obj(b,"/api/projects/bench/healthz")["disk_tile_cache"]
def metrics(v):return {"p50_ms":statistics.median(v),"p95_ms":sorted(v)[int(len(v)*.95)],"mean_ms":statistics.mean(v)}
with tempfile.TemporaryDirectory() as work:
 r=pathlib.Path(work);(r/"projects").mkdir()
 (r/"source.ppm").write_bytes(b"P6\n256 256\n255\n"+random.Random(42).randbytes(256*256*3))
 span=40075016.68557849/16
 subprocess.run([shutil.which("gdal_translate"),"-q","-of","GTiff","-a_srs","EPSG:3857","-a_ullr","0","0",str(span),str(-span),str(r/"source.ppm"),str(r/"source.tif")],check=True)
 (r/"config.json").write_text(json.dumps({"renderer":"cpu","layers":[{"id":"image","title":"Raster","kind":"raster","path":"source.tif"}]}))
 with renderer(r,0) as b:
  obj(b,"/api/projects/bench",{"title":"L1 benchmark","clone_configured":True})
  original,h=call(b,TILE);assert h.get("X-Map-Cache")=="MISS",h
  assert original.startswith(b"\x89PNG") and len(original)>100_000,len(original)
 times={0:[],1:[]};reports=[]
 for mode in [0,1,1,0]:
  with renderer(r,mode) as b:
   for _ in range(10):
    data,h=call(b,TILE);assert data==original and h.get("X-Map-Cache")=="HIT"
   sample=[]
   for _ in range(80):
    t=time.perf_counter_ns();data,h=call(b,TILE);sample.append((time.perf_counter_ns()-t)/1e6)
    assert data==original and h.get("X-Map-Cache")=="HIT"
   times[mode].extend(sample)
   st=stats(b);assert st["l1_enabled"]==bool(mode)
   assert (st["l1_hits"]>=80 and st["l1_promotions"]>=1) if mode else (st["l1_hits"]==st["l1_promotions"]==0)
   reports.append({"l1":bool(mode),"metrics":metrics(sample),"l1_hits":st["l1_hits"],"l1_promotions":st["l1_promotions"]})
 print(json.dumps({"png_bytes":len(original),"sha256":hashlib.sha256(original).hexdigest(),"disk":metrics(times[0]),"l1":metrics(times[1]),"runs":reports},indent=2))
