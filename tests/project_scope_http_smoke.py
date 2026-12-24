"""Actual standalone server scoped render/persistence, no external database."""
import contextlib, io, json, os, pathlib, socket, subprocess, sys, tempfile, time
import urllib.error, urllib.request, urllib.parse, zipfile
from PIL import Image

binary = pathlib.Path(sys.argv[1]).resolve()

def call(base, path, method="GET", body=None):
    req = urllib.request.Request(
        base + path, method=method,
        data=json.dumps(body).encode() if body is not None else None,
        headers={"Content-Type": "application/json"},
    )
    try:
        with urllib.request.urlopen(req, timeout=30) as f:
            return f.status, f.headers, f.read()
    except urllib.error.HTTPError as e:
        return e.code, e.headers, e.read()

def ok(base, path, method="GET", body=None):
    status, headers, raw = call(base, path, method, body)
    assert status == 200, (path, status, raw[:200])
    return headers, raw

def center(raw):
    return Image.open(io.BytesIO(raw)).convert("RGBA").getpixel((128,128))

@contextlib.contextmanager
def renderer(root):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0)); port=sock.getsockname()[1]
    base=f"http://127.0.0.1:{port}"
    env=dict(os.environ, MAP_BIND=f"127.0.0.1:{port}", MAP_CONFIG=str(root/"config.json"),
             MAP_RENDERER="cpu", MAP_AI_ENABLE="0", MAP_PROJECTS_DIR=str(root/"projects"), MAP_PATTERNS_DIR=str(root/"global-patterns"))
    env.pop("MAP_WEB_DIST",None)
    proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(120):
            try:
                if call(base,"/healthz")[0]==200: break
            except OSError: pass
            time.sleep(.1)
        else: raise AssertionError("renderer readiness timeout")
        yield base
    finally:
        proc.terminate()
        try: proc.wait(timeout=5)
        except subprocess.TimeoutExpired: proc.kill();proc.wait()

with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d)
    geom={"type":"FeatureCollection","features":[{"type":"Feature","properties":{},"geometry":
          {"type":"Polygon","coordinates":[[[-20,-20],[20,-20],[20,20],[-20,20],[-20,-20]]]}}]}
    (root/"data.geojson").write_text(json.dumps(geom))
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","layers":[{"id":"same","title":"Same","kind":"geojson","path":"data.geojson","style":{"fill":[0,1,0,1]}}]}))
    def tile(base,slug):
        h,b=ok(base,f"/api/projects/{slug}/tiles/same/0/0/0.png?renderer=cpu")
        assert h.get("Cache-Control")=="no-store"
        return center(b)
    def ordered_png(base):
        prefix="/api/projects/order"
        layers=[l["id"] for l in json.loads(ok(base,prefix+"/layers")[1]) if l["visible"]]
        query=urllib.parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",
            BBOX="-100000,-100000,100000,100000",WIDTH=64,HEIGHT=64,LAYERS=",".join(layers),STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",renderer="cpu"))
        _,raw=ok(base,prefix+"/wms?"+query)
        return Image.open(io.BytesIO(raw)).convert("RGBA")
    with renderer(root) as b:
        for slug,color in [("alpha",[1,0,0,1]),("beta",[0,0,1,1])]:
            _,raw=ok(b,"/api/projects/"+slug,"POST",{"title":slug})
            draft=json.loads(raw)["active"]
            assert tile(b,slug)==(0,255,0,255)
            draft["nodes"][0]["style"]["fill"]=color
            ok(b,"/api/projects/"+slug,"PUT",draft)
        assert tile(b,"alpha")==(255,0,0,255) and tile(b,"beta")==(0,0,255,255)
        assert call(b,"/api/projects/alpha/layers/same/query-preview","POST",{"limit":7})[0]==400
        assert call(b,"/api/projects/alpha/layers/unknown/query-preview","POST",{"limit":7})[0]==404
        assert call(b,"/api/projects/unknown/layers/same/query-preview","POST",{"limit":7})[0]==404

        legacy_headers, legacy_bytes = ok(b,"/tiles/same/0/0/0.png?renderer=cpu")
        assert legacy_headers.get("Cache-Control")=="private, max-age=30"
        assert center(legacy_bytes)==(0,255,0,255)
        svg=b'<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><circle cx="5" cy="5" r="3" fill="#147852"/></svg>'
        def upload(path):
            req=urllib.request.Request(b+path,data=svg,headers={"Content-Type":"image/svg+xml"})
            with urllib.request.urlopen(req,timeout=30) as f:
                assert f.status==200 and f.headers.get("Cache-Control")=="no-store"
                return json.load(f)["asset_id"]
        scoped_id=upload("/api/projects/alpha/patterns")
        assert upload("/patterns")==scoped_id
        h,_=ok(b,"/patterns/"+scoped_id);assert h.get("Cache-Control")=="private,max-age=31536000,immutable"
        h,_=ok(b,"/api/projects/alpha/patterns/"+scoped_id);assert h.get("Cache-Control")=="no-store"
        code,h,_=call(b,"/api/projects/beta/patterns/"+scoped_id)
        assert code==404 and h.get("Cache-Control")=="no-store"
        assert b"/api/projects/alpha/wms?" in ok(b,"/api/projects/alpha/wms?SERVICE=WMS&REQUEST=GetCapabilities")[1]
        q="?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&SRS=EPSG:3857&BBOX=-20037508.34,-20037508.34,20037508.34,20037508.34&WIDTH=256&HEIGHT=256&LAYERS=same&STYLES=&FORMAT=image/png&TRANSPARENT=TRUE"
        assert center(ok(b,"/api/projects/alpha/wms"+q)[1])==(255,0,0,255)
        _,raw=ok(b,"/api/projects/beta/exports/xyz","POST",{"zoom":0,"tile_range":{"x_min":0,"x_max":0,"y_min":0,"y_max":0},"layers":[{"id":"same"}],"renderer":"cpu"})
        with zipfile.ZipFile(io.BytesIO(raw)) as z:
            assert z.testzip() is None
            assert center(z.read("same/0/0/0.png"))==(0,0,255,255)
            m=json.loads(z.read("manifest.json")); assert m["project"]=="beta" and m["complete"]
        assert call(b,"/api/projects/unknown/layers")[0]==404
        assert call(b,"/api/projects/alpha/catalog/not-allowed/unknown")[0]==404
        source=json.loads(ok(b,"/api/projects/alpha/available-sources")[1])
        assert source["configured"][0]["id"]=="same" and "dsn_env" not in json.dumps(source)
        _,raw=ok(b,"/api/projects/alpha");draft=json.loads(raw)["active"]
        draft["sources"][0]["layer_id"]="not-allowed"
        assert call(b,"/api/projects/alpha","PUT",draft)[0]==400
        assert tile(b,"alpha")==(255,0,0,255)
        _,raw=ok(b,"/api/projects/alpha");draft=json.loads(raw)["active"]
        original_style=draft["nodes"][0]["style"]
        draft["nodes"][0].update(min_zoom=1,max_zoom=2)
        _,raw=ok(b,"/api/projects/alpha","PUT",draft)
        assert json.loads(raw)["active"]["nodes"][0]["style"]==original_style
        for z in range(4):
            xy=0 if z==0 else 2**(z-1)
            _,png=ok(b,f"/api/projects/alpha/tiles/same/{z}/{xy}/{xy}.png?renderer=cpu")
            xyz=Image.open(io.BytesIO(png)).convert("RGBA")
            assert bool(xyz.getchannel("A").getbbox())==(z in (1,2))
            o=20037508.342789244; span=2*o/2**z
            x0=-o+xy*span; y1=o-xy*span
            params=urllib.parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",
                BBOX=f"{x0},{y1-span},{x0+span},{y1}",WIDTH=256,HEIGHT=256,LAYERS="same",STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",renderer="cpu"))
            _,wms=ok(b,"/api/projects/alpha/wms?"+params)
            assert Image.open(io.BytesIO(wms)).convert("RGBA").tobytes()==xyz.tobytes()
            status,_,archive=call(b,"/api/projects/alpha/exports/xyz","POST",{"zoom":z,"tile_range":{"x_min":xy,"x_max":xy,"y_min":xy,"y_max":xy},"layers":[{"id":"same"}],"renderer":"cpu"})
            if z in (1,2):
                assert status==200
                with zipfile.ZipFile(io.BytesIO(archive)) as f:
                    assert Image.open(io.BytesIO(f.read(f"same/{z}/{xy}/{xy}.png"))).convert("RGBA").tobytes()==xyz.tobytes()
            else:
                assert status==400
        assert tile(b,"beta")==(0,0,255,255)
        draft["nodes"][0].update(min_zoom=2,max_zoom=1)
        assert call(b,"/api/projects/alpha","PUT",draft)[0]==400
        assert json.loads(ok(b,"/api/projects/alpha")[1])["active"]["nodes"][0]["min_zoom"]==1
        prefix="/api/projects/order"
        ok(b,prefix,"POST",{"title":"Order","clone_configured":False})
        def leaf(id,color,visible=True):
            return {"kind":"layer","id":id,"title":id,"source_id":"src","visible":visible,"style":{"fill":color}}
        group_a={"kind":"group","id":"a","title":"A","children":[leaf("red",[1,0,0,1]),leaf("green",[0,1,0,1])]}
        group_b={"kind":"group","id":"b","title":"B","children":[leaf("blue",[0,0,1,1]),leaf("hidden",[1,1,0,1],False)]}
        empty={"kind":"group","id":"empty","title":"Empty","children":[]}
        draft={"title":"Order","sources":[{"kind":"configured","id":"src","layer_id":"same"}],"nodes":[group_a,empty,group_b]}
        ok(b,prefix,"PUT",draft);assert ordered_png(b).getpixel((32,32))==(0,0,255,255)
        draft["nodes"]=[empty,group_b,group_a];ok(b,prefix,"PUT",draft)
        assert [l["id"] for l in json.loads(ok(b,prefix+"/layers")[1])]==["blue","hidden","red","green"]
        rendered=ordered_png(b);assert rendered.getpixel((32,32))==(0,255,0,255)
        expected_ordered_rgba=rendered.tobytes()
    with renderer(root) as b:
        assert set(p["id"] for p in json.loads(ok(b,"/api/projects")[1])["projects"])=={"alpha","beta","order"}
        assert tile(b,"alpha")== (0,0,0,0) and tile(b,"beta")==(0,0,255,255)
        assert json.loads(ok(b,"/api/projects/alpha")[1])["active"]["nodes"][0]["max_zoom"]==2
        _,png=ok(b,"/api/projects/alpha/tiles/same/1/1/1.png?renderer=cpu")
        assert Image.open(io.BytesIO(png)).convert("RGBA").getchannel("A").getbbox()
        saved=json.loads(ok(b,"/api/projects/order")[1])["active"]
        assert [n["id"] for n in saved["nodes"]]==["empty","b","a"] and not saved["nodes"][1]["children"][1]["visible"]
        assert ordered_png(b).tobytes()==expected_ordered_rgba
print("Actual standalone HTTP: scoped XYZ/WMS/ZIP colors, manifest, no-store, aliases, legacy, inclusive zoom gates, sibling group order and process restart verified")
