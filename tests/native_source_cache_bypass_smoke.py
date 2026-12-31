"""Actual native-store cache bypass for the verified Monaco fixture z16/34120/23896.
Usage: python tests/native_source_cache_bypass_smoke.py <native-binary> <fixture-config.json> <geoparquet|clickhouse>
Pass source worker/read-only service settings via the ordinary MAP_DUCKDB_* / MAP_CLICKHOUSE_* environment.
ClickHouse must be a fixture-only service already running in same shell.
No external source mutation; temporary project store/PNG cache.
"""
import contextlib,hashlib,json,os,pathlib,socket,subprocess,sys,tempfile,time
from urllib.request import Request,urlopen
BIN=pathlib.Path(sys.argv[1]).resolve();config=pathlib.Path(sys.argv[2]).resolve();kind=sys.argv[3]
def call(b,path,body=None):
 req=Request(b+path,data=None if body is None else json.dumps(body).encode(),headers={"Content-Type":"application/json"})
 with urlopen(req,timeout=90) as res:return res.read(),res.headers
def obj(b,path,body=None):return json.loads(call(b,path,body)[0])
def port():
 with socket.socket() as s:s.bind(("127.0.0.1",0));return s.getsockname()[1]
with tempfile.TemporaryDirectory() as work:
 r=pathlib.Path(work);(r/"projects").mkdir()
 b=f"http://127.0.0.1:{port()}"
 env={k:v for k,v in os.environ.items() if not k.startswith("MAP_") or k.startswith(("MAP_DUCKDB_","MAP_CLICKHOUSE_"))}
 env.update(MAP_BIND=b.removeprefix("http://"),MAP_CONFIG=str(config),MAP_RENDERER="cpu",MAP_PROJECTS_DIR=str(r/"projects"),MAP_AI_ENABLE="0",MAP_DISK_TILE_CACHE_MODE="read-write",MAP_DISK_TILE_CACHE_EPOCH="native-source-bypass",MAP_DISK_TILE_CACHE_DIR=str(r/"png-cache"),MAP_DISK_TILE_CACHE_MAX_MIB="16",MAP_DISK_TILE_CACHE_TTL_SECS="180",MAP_DISK_TILE_CACHE_L1="1",MAP_LOG_LEVEL="warn")
 with (r/"server.log").open("a+") as log:
  p=subprocess.Popen([str(BIN)],cwd=r,env=env,stdout=log,stderr=log)
  try:
   for _ in range(160):
    assert p.poll() is None
    try:
     health=obj(b,"/healthz")
     if health["status"]=="ok":break
    except OSError:pass
    time.sleep(.15)
   else:raise AssertionError("native renderer readiness")
   assert not health["disk_tile_cache"]["enabled"] and not health["oblique_disk_tile_cache"]["enabled"],health
   layers={l["id"]:l for l in obj(b,"/layers")}
   assert layers["buildings"]["kind"]==kind and layers["buildings"]["source_access"]=="direct-uncached"
   obj(b,"/api/projects/native-fixture",{"title":"Native fixture","clone_configured":True})
   scoped=obj(b,"/api/projects/native-fixture/healthz")
   assert not scoped["disk_tile_cache"]["enabled"] and not scoped["oblique_disk_tile_cache"]["enabled"]
   prefix="/api/projects/native-fixture"
   xyz="16/34120/23896.png"
   routes=[("/composite/"+xyz+"?layers=buildings,minor-roads&renderer=cpu","x-map-cache","MISS"),
   ("/tiles3d/"+xyz+"?layers=buildings,minor-roads&tilt=45&azimuth=135&dem=off&quality=performance&light_quality=0&weather=clear&renderer=raster","x-map-3d-cache","rendered")]
   results={}
   for prefix in ("","/api/projects/native-fixture"):
    for path,header,expect in routes:
     a,h=call(b,prefix+path);c,h2=call(b,prefix+path)
     assert a==c and a.startswith(b"\x89PNG") and h.get(header)==h2.get(header)==expect,(prefix,path,h.get(header),h2.get(header))
     results[prefix+path]={"cache_header":expect,"bytes":len(a),"sha256":hashlib.sha256(a).hexdigest()}
   print(json.dumps({"storage":kind,"root_disk_enabled":False,"project_disk_enabled":False,"routes":results},indent=2))
  except Exception:
   log.seek(0); print(log.read()[-6000:]);raise
  finally:
   p.terminate()
   try:p.wait(timeout=10)
   except subprocess.TimeoutExpired:p.kill();p.wait()
