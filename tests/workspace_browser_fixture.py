"""Isolated native PostGIS/Chromium fixture; never modifies production data."""
import json,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.request
from terrain_smoke import fixtures as dem_fixtures
binary=pathlib.Path(sys.argv[1]).resolve();output=pathlib.Path(sys.argv[2]).resolve()
repo=pathlib.Path(__file__).resolve().parents[1]
assert os.environ.get("MAP_TILE_TEST_POSTGIS_DSN"),"read-only CI fixture connection required"
with tempfile.TemporaryDirectory() as work:
 root=pathlib.Path(work)
 # Reuse the documented deterministic 41×41 UTM numeric elevation fixture.
 dem_fixtures(root/"dem")
 cfg={"renderer":"cpu","view":{"lon":37.6,"lat":55.7,"zoom":14},"layers":[{"id":"places","title":"Места · тест","kind":"postgis","min_zoom":15,"max_zoom":22,"max_scale_denominator":1000000000,"style":{"point":[.2,.3,.8,1],"radius":8}}],"catalog":{"sources":[{"id":"fixture-db","title":"Тестовый PostGIS","dsn_env":"MAP_TILE_TEST_POSTGIS_DSN","tables":[{"id":"places","schema":"map_tile_test","table":"places","geometry_column":"geom"}]}],"trees":[{"source_id":"fixture-db","table_id":"places","nodes":[{"kind":"layer","layer_id":"places"}]}]}}
 (root/"config.json").write_text(json.dumps(cfg))
 with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
 env=dict({k:v for k,v in os.environ.items() if not k.startswith("MAP_AI_")},MAP_CONFIG=str(root/"config.json"),MAP_RENDERER="cpu",MAP_PROJECT_EDITABLE_SOURCE_ZOOM="1",MAP_BIND=f"127.0.0.1:{port}",MAP_AI_ENABLE="auto",MAP_AI_UI_CONFIG="1",MAP_AI_AGENT="1",MAP_AI_AGENT_COLUMNS="name,category",MAP_PROJECTS_DIR=str(root/"projects"),MAP_PATTERNS_DIR=str(root/"patterns"),MAP_WEB_DIST=str(repo/"web/dist"))
 log=root/"server.log"
 with log.open("wb") as stream:
  proc=subprocess.Popen([str(binary)],cwd=repo,env=env,stdout=stream,stderr=subprocess.STDOUT)
  try:
   base=f"http://127.0.0.1:{port}"
   for _ in range(120):
    try:
     with urllib.request.urlopen(base+"/healthz",timeout=1) as r:
      if r.status==200:break
    except OSError:pass
    if proc.poll() is not None:raise RuntimeError("native renderer exited")
    time.sleep(.15)
   else:raise RuntimeError("native renderer readiness")
   subprocess.run(["node",str(repo/"tests/project_workspace_browser_smoke.mjs"),base,str(output),str(root/"dem/fixture.tif")],check=True,timeout=420)
  except Exception:
   print(log.read_text(errors="replace")[-6000:],file=sys.stderr);raise
  finally:
   proc.terminate()
   try:proc.wait(timeout=5)
   except subprocess.TimeoutExpired:proc.kill();proc.wait()
