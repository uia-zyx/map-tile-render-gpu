"""Actual local project history, native PNG rendering, rollback/restart and browser dialog."""
import contextlib, copy, io, json, os, pathlib, socket, subprocess, sys, tempfile, time
import urllib.error, urllib.request, urllib.parse
from PIL import Image

ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(sys.argv[1]).resolve()
EVIDENCE=pathlib.Path(sys.argv[2]).resolve() if len(sys.argv)>2 else None
if EVIDENCE:EVIDENCE.mkdir(parents=True,exist_ok=True)

def call(base,path,method="GET",body=None,expected=None,code=200,raw=False):
    headers={"Content-Type":"application/json"}
    if expected:headers["If-Match"]=f'"{expected}"'
    req=urllib.request.Request(base+path,method=method,headers=headers,
        data=(json.dumps(body).encode() if body is not None else None))
    try:
        with urllib.request.urlopen(req,timeout=40) as res:status,data=res.status,res.read()
    except urllib.error.HTTPError as e:status,data=e.code,e.read()
    assert status==code,(path,status,data[:400])
    return data if raw else json.loads(data)

@contextlib.contextmanager
def renderer(root,public=False):
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    url=f"http://127.0.0.1:{port}"
    env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
    env.update(MAP_CONFIG=str(root/"config.json"),MAP_BIND=f"127.0.0.1:{port}",
        MAP_WEB_DIST=str(ROOT/"web/dist"),
        MAP_RENDERER="cpu",MAP_AI_ENABLE="0",MAP_PUBLIC_VIEWER=str(int(public)))
    if not public:
        env["MAP_PROJECTS_DIR"]=str(root/"projects")
        env["MAP_PATTERNS_DIR"]=str(root/"patterns")
    # Default verbose tracing can fill an undrained pipe while Chromium
    # sends map tile requests. Capture in a file, keeping native diagnostics
    # without blocking the actual project API on browser history selection.
    log=tempfile.TemporaryFile()
    proc=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=log)
    try:
        for i in range(160):
            if proc.poll() is not None:
                log.seek(0)
                raise AssertionError(("renderer exited",log.read().decode(errors="replace")))
            try:
                if call(url,"/healthz")["status"]=="ok":break
            except OSError:pass
            time.sleep(.15)
        else:raise AssertionError("renderer readiness")
        yield url
    finally:
        proc.terminate()
        try:proc.wait(timeout=10)
        except subprocess.TimeoutExpired:proc.kill();proc.wait()
        log.close()

def at(base,slug):return call(base,f"/api/projects/{slug}")
def hist(base,slug):return call(base,f"/api/projects/{slug}/history")
def pix(base,slug):
    raw=call(base,f"/api/projects/{slug}/tiles/area/0/0/0.png?renderer=cpu",raw=True)
    return Image.open(io.BytesIO(raw)).convert("RGBA").getpixel((128,128))
def edit(base,slug,style,revision):
    active=at(base,slug)["active"]
    active["nodes"][0]["style"]["fill"]=style
    return call(base,f"/api/projects/{slug}","PUT",active,expected=revision)
def rollback(base,slug,target,expected,code=200):
    return call(base,f"/api/projects/{slug}/history/{target}/rollback","POST",{"expected_revision":expected},code=code)

with tempfile.TemporaryDirectory() as work:
    root=pathlib.Path(work)
    geom={"type":"FeatureCollection","features":[{"type":"Feature","properties":{"name":"marker"},"geometry":
          {"type":"Polygon","coordinates":[[[-20,-20],[20,-20],[20,20],[-20,20],[-20,-20]]]}}]}
    (root/"data.geojson").write_text(json.dumps(geom))
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","view":{"lon":0,"lat":0,"zoom":2},"layers":[
        {"id":"area","title":"Area","kind":"geojson","path":"data.geojson","style":{"fill":[0,1,0,1]}}]}))
    with renderer(root) as b:
        a=call(b,"/api/projects/alpha","POST",{"title":"History A"})
        peer=call(b,"/api/projects/beta","POST",{"title":"History B"})
        original=a["revision"];assert hist(b,"alpha")["current_revision"]==original
        assert pix(b,"alpha")==pix(b,"beta")==(0,255,0,255)
        blue=edit(b,"beta",[0,0,1,1],peer["revision"])
        # Two independent readers save against one immutable current revision.
        red=edit(b,"alpha",[1,0,0,1],original)
        assert red["revision"]!=original and pix(b,"alpha")== (255,0,0,255)
        call(b,"/api/projects/alpha","PUT",a["active"],expected=original,code=409)
        assert at(b,"alpha")==red
        h=hist(b,"alpha");assert len(h["revisions"])==2 and h["current_revision"]==red["revision"]
        d=call(b,f"/api/projects/alpha/history/{original}/diff")
        assert d["nodes"]["changed"]==1 and d["target_revision"]==original
        assert "data.geojson" not in json.dumps(h) and '"draft"' not in json.dumps(d)
        assert original not in {x["revision"] for x in hist(b,"beta")["revisions"]}
        call(b,f"/api/projects/beta/history/{original}/diff",code=404)
        rollback(b,"alpha",original,original,409)
        restored=rollback(b,"alpha",original,red["revision"])
        assert set(restored)=={"id","applied","revision"} and restored["revision"] not in (original,red["revision"])
        assert pix(b,"alpha")== (0,255,0,255) and pix(b,"beta")== (0,0,255,255)
        assert at(b,"beta")["revision"]==blue["revision"]
        assert hist(b,"alpha")["revisions"][0]["reason"]=="rollback"
        assert hist(b,"alpha")["revisions"][0]["restored_from"]==original
        if EVIDENCE:
            edit(b,"alpha",[1,0,0,1],restored["revision"])
            subprocess.run(["node",str(ROOT/"tests/project_history_browser_smoke.mjs"),b,str(EVIDENCE)],check=True)
            assert pix(b,"alpha")== (0,255,0,255)
        before=at(b,"alpha")
        # Integration with linked styles and project palettes: full typed
        # snapshots preserve references, definitions and swatches, not merely
        # materialized layer paint. Rollback revalidates the linked structure.
        linked=call(b,"/api/projects/gamma","POST",{"title":"History linked styles"})
        linked_doc=linked["active"]
        linked_paint=copy.deepcopy(linked_doc["nodes"][0]["style"]);linked_paint["fill"]=[1,0,0,1]
        linked_doc["style_library"]=[{"id":"shared","title":"Shared appearance","style":linked_paint}]
        linked_doc["palettes"]=[{"id":"colors","title":"Project swatches","colors":[[1,0,0,1],[0,1,0,1]]}]
        linked_doc["nodes"][0]["style_ref"]="shared"
        linked_doc["nodes"][0]["style"]=copy.deepcopy(linked_paint)
        linked_red=call(b,"/api/projects/gamma","PUT",linked_doc,expected=linked["revision"])
        assert pix(b,"gamma")== (255,0,0,255)
        linked_edit=copy.deepcopy(linked_red["active"])
        linked_edit["style_library"][0]["style"]["fill"]=[0,0,1,1]
        linked_edit["nodes"][0]["style"]=copy.deepcopy(linked_edit["style_library"][0]["style"])
        linked_edit["palettes"][0]["colors"]=[[0,0,1,1]]
        linked_blue=call(b,"/api/projects/gamma","PUT",linked_edit,expected=linked_red["revision"])
        assert pix(b,"gamma")== (0,0,255,255)
        linked_diff=call(b,f"/api/projects/gamma/history/{linked_red['revision']}/diff")
        assert set(linked_diff["metadata"])=={"style_library","palettes"}
        rollback(b,"gamma",linked_red["revision"],linked_blue["revision"])
        linked_before=at(b,"gamma")
        assert linked_before["active"]==linked_red["active"] and pix(b,"gamma")== (255,0,0,255)
    with renderer(root) as b:
        assert at(b,"alpha")==before and pix(b,"alpha")== (0,255,0,255)
        assert pix(b,"beta")== (0,0,255,255)
        assert hist(b,"alpha")["current_revision"]==before["revision"]
        assert at(b,"gamma")==linked_before and pix(b,"gamma")== (255,0,0,255)
        assert hist(b,"gamma")["current_revision"]==linked_before["revision"]
        # A long editing session retains only a fixed-size immutable history.
        for n in range(20):
            active=at(b,"alpha")
            next_draft=copy.deepcopy(active["active"]);next_draft["title"]=f"History edit {n}"
            call(b,"/api/projects/alpha","PUT",next_draft,expected=active["revision"])
        assert len(hist(b,"alpha")["revisions"])==16
        call(b,f"/api/projects/alpha/history/{original}/diff",code=404)
        assert (root/"data.geojson").read_text()==json.dumps(geom)
    with renderer(root,public=True) as b:
        call(b,"/api/projects/alpha/history",code=403)
        rollback(b,"alpha",original,original,403)
        call(b,"/api/projects/alpha",code=503)
    print("PROJECT HISTORY PASS: revisions, stale conflicts, metadata-only diff, rollback PNG, isolated projects, restart, retention, linked styles/palettes, read-only public guard")
