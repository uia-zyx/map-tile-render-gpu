"""Actual unchanged executable, HTTP routes and legacy tracing target contract."""
import json,os,socket,subprocess,sys,tempfile,time
from pathlib import Path
from style_expressions_http_smoke import ok,request
from symbol_passes_http_smoke import fixture
ROOT=Path(__file__).resolve().parents[1]
BIN=Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory(prefix="map-source-layout-") as temp:
    root=Path(temp);fixture(root)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    base=f"http://127.0.0.1:{port}"
    env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
    env.update(MAP_CONFIG=str(root/"config.json"),MAP_RENDERER="cpu",MAP_BIND=f"127.0.0.1:{port}",
        MAP_PROJECTS_DIR=str(root/"projects"),MAP_WEB_DIST=str(ROOT/"web/dist"),MAP_AI_ENABLE="0",MAP_LOG_FORMAT="json",
        RUST_LOG="off,map_tile_render_gpu=info,map_tile_render_gpu::wms=debug,map_observability=info")
    log=root/"server.log"
    with log.open("wb") as stream:
        proc=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=stream,stderr=subprocess.STDOUT)
        try:
            for _ in range(150):
                assert proc.poll() is None,"server exited"
                try:
                    if request(base,"/healthz")[0]==200:break
                except OSError:pass
                time.sleep(.1)
            else:raise AssertionError("renderer readiness")
            health=json.loads(ok(base,"/healthz"));assert health["backend"]=="cpu"
            assert {l["id"] for l in json.loads(ok(base,"/layers"))}=={"roads","areas","points"}
            assert ok(base,"/tiles/roads/2/2/2.png?renderer=cpu").startswith(b"\x89PNG\r\n\x1a\n")
            assert b"WMS_Capabilities" in ok(base,"/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities")
            assert b"/assets/" in ok(base,"/studio")
        except BaseException:
            stream.flush();print(log.read_text(errors="replace")[-4000:],file=sys.stderr);raise
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()
    events=[]
    for line in log.read_text(errors="replace").splitlines():
        try:events.append(json.loads(line))
        except ValueError:pass
    def has(target,message):return any(e.get("target")==target and message in str(e.get("fields",{}).get("message","")) for e in events)
    assert has("map_tile_render_gpu","map renderer ready")
    assert has("map_tile_render_gpu::wms","configured WMS tile workers")
    assert has("map_observability","request_complete")
    print("SOURCE LAYOUT HTTP PASS: old executable, health/layers/XYZ/WMS/Studio and old RUST_LOG targets")
