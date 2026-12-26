"""Actual native managed GeoPackage/SQLite + CPU PNG/WMS and persistent revision smoke."""
import contextlib, io, json, os, pathlib, socket, sqlite3, subprocess, sys, tempfile, time
import urllib.error, urllib.request, urllib.parse
from PIL import Image
from osgeo import ogr
binary=pathlib.Path(sys.argv[1]).resolve()
repo=pathlib.Path(__file__).resolve().parents[1]
def call(base,path,method="GET",body=None,revision=None):
    req=urllib.request.Request(base+path,method=method,data=json.dumps(body).encode() if body is not None else None,
        headers={"Content-Type":"application/json",**({"If-Match":'"'+revision+'"'} if revision else {})})
    try:
        with urllib.request.urlopen(req,timeout=30) as r: return r.status,r.read()
    except urllib.error.HTTPError as e:return e.code,e.read()
def ok(b,path,method="GET",body=None,revision=None):
    status,raw=call(b,path,method,body,revision)
    assert status==200,(path,status,raw[:200])
    return raw
def png(raw):return Image.open(io.BytesIO(raw)).convert("RGBA")
@contextlib.contextmanager
def server(root):
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    b=f"http://127.0.0.1:{port}"
    env=dict(os.environ,MAP_BIND=f"127.0.0.1:{port}",MAP_CONFIG=str(root/"config.json"),MAP_RENDERER="cpu",MAP_PROJECTS_DIR=str(root/"projects"),
        MAP_PATTERNS_DIR=str(root/"patterns"),MAP_WEB_DIST=str(repo/"web/dist"),MAP_DISK_TILE_CACHE_MODE="read-write",
        MAP_DISK_TILE_CACHE_DIR=str(root/"cache"),MAP_DISK_TILE_CACHE_EPOCH="drawings-smoke",MAP_DISK_TILE_CACHE_MAX_MIB="32")
    with (root/"server.log").open("ab") as log:
        proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(150):
                try:
                    if call(b,"/healthz")[0]==200:break
                except OSError:pass
                time.sleep(.1)
            else:raise AssertionError("renderer unavailable")
            yield b
        finally:
            proc.terminate();proc.wait(timeout=10)
            if sys.exc_info()[0]:print((root/"server.log").read_text(errors="replace")[-8000:])
with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d)
    (root/"base.geojson").write_text('{"type":"FeatureCollection","features":[]}')
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","layers":[{"id":"base","title":"Base","kind":"geojson","path":"base.geojson"}]}))
    prefix="/api/projects/alpha"; saved={}
    def project(b,slug):return json.loads(ok(b,"/api/projects/"+slug,"POST",{"title":slug,"clone_configured":False}))
    def tile(b,key):return ok(b,prefix+"/tiles/"+key+"/0/0/0.png?renderer=cpu")
    with server(root) as b:
        active=project(b,"alpha")
        beta=project(b,"beta")
        entries=[("point","a",{"type":"Point","coordinates":[0,0]}),("line","b",{"type":"LineString","coordinates":[[-45,0],[45,0]]}),("polygon","c",{"type":"Polygon","coordinates":[[[-40,-20],[40,-20],[40,20],[-40,20],[-40,-20]]]})]
        for kind,char,geometry in entries:
            key="draw-"+char*16
            active=json.loads(ok(b,prefix+"/drawings","POST",{"id":key,"title":kind,"geometry":kind,"expected_revision":active["revision"]}))
            empty=tile(b,key)
            assert not png(empty).getbbox()
            request={"expected_revision":active["revision"],"expected_data_revision":0,"feature":geometry,"name":"Feature "+kind,"note":"test"}
            if kind=="polygon":
                wrong=dict(request,feature={"type":"Polygon","coordinates":[[[0,0],[5,5],[0,5],[5,0],[0,0]]]})
                assert call(b,prefix+"/drawings/"+key+"/features","POST",wrong)[0]==400
            active=json.loads(ok(b,prefix+"/drawings/"+key+"/features","POST",request))
            assert call(b,prefix+"/drawings/"+key+"/features","POST",request)[0]==409
            data=tile(b,key)
            assert data!=empty and png(data).getbbox(),kind
            assert tile(b,key)==data
            saved[key]=data
        point="draw-"+"a"*16
        q=urllib.parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX="-20037508.34,-20037508.34,20037508.34,20037508.34",WIDTH=256,HEIGHT=256,LAYERS=point,STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",renderer="cpu"))
        before=png(ok(b,prefix+"/wms?"+q)).getpixel((128,128))
        draft=active["active"]
        node=next(n for n in draft["nodes"] if n["id"]==point)
        node["style"]["point"]=[0,0,1,1]
        node["style"]["radius"]=10
        active=json.loads(ok(b,prefix,"PUT",draft,active["revision"]))
        after=png(ok(b,prefix+"/wms?"+q)).getpixel((128,128))
        assert before!=after and after==(0,0,255,255),(before,after)
        saved[point]=tile(b,point)
        assert call(b,"/api/projects/beta/drawings/"+point+"/features","POST",{"expected_revision":beta["revision"],"expected_data_revision":0,"feature":entries[0][2]})[0]==404
        assert not (root/"projects/beta/drawings.gpkg").exists()
        db=root/"projects/alpha/drawings.gpkg"
        ds=ogr.Open(str(db)); assert ds is not None
        for kind,char,_ in entries:
            layer=ds.GetLayerByName("draw_"+char*16)
            assert layer is not None and layer.GetFeatureCount()==1 and layer.GetSpatialRef().GetAuthorityCode(None)=="4326"
            f=layer.GetNextFeature();assert f.GetField("name")=="Feature "+kind
        ds=None
        with sqlite3.connect(db) as conn: assert conn.execute("PRAGMA integrity_check").fetchone()==("ok",)
        project(b,"browser")
        if len(sys.argv)>2:
            subprocess.run(["node",str(repo/"tests/drawings_browser_smoke.mjs"),b,sys.argv[2]],cwd=repo,check=True)
            browser=json.loads(ok(b,"/api/projects/browser"))["active"]; browser_saved={}
            browser_db=ogr.Open(str(root/"projects/browser/drawings.gpkg")); assert browser_db
            for title,counts in [("Browser arc",None),("Browser shapes",[65,65,5,5,7])]:
                key=next(node["id"] for node in browser["nodes"] if node["title"]==title)
                source=next(source for source in browser["sources"] if source["id"]==key)
                layer=browser_db.GetLayerByName(key.replace("-","_"))
                assert layer and layer.GetSpatialRef().GetAuthorityCode(None)=="4326"
                assert layer.GetFeatureCount()==(1 if counts is None else len(counts))
                for i,feature in enumerate(layer):
                    g=feature.GetGeometryRef();assert g.IsValid() and not g.IsEmpty()
                    if counts is None:
                        assert g.GetGeometryName()=="LINESTRING" and 3<g.GetPointCount()<=75
                    else:
                        assert g.GetGeometryName()=="POLYGON" and g.GetGeometryRef(0).GetPointCount()==counts[i],(title,i,g.ExportToWkt())
                bprefix="/api/projects/browser"
                raw=ok(b,bprefix+"/tiles/"+key+"/0/0/0.png?renderer=cpu");assert png(raw).getbbox()
                params=urllib.parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX="-20037508.342789244,-20037508.342789244,20037508.342789244,20037508.342789244",WIDTH=256,HEIGHT=256,LAYERS=key,STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",renderer="cpu"))
                wms=png(ok(b,bprefix+"/wms?"+params))
                assert all(a==c or not a[3] and not c[3] for a,c in zip(png(raw).getdata(),wms.getdata())),title
                browser_saved[key]=raw
            browser_db=None
            print("DRAWING SHAPES NATIVE PASS: real projected browser controls persist valid arc and five polygon shapes to GeoPackage; exact WMS/XYZ pixels.")

    with server(root) as b:
        for key,data in saved.items():assert tile(b,key)==data,key
        if len(sys.argv)>2:
            for key,data in browser_saved.items():assert ok(b,"/api/projects/browser/tiles/"+key+"/0/0/0.png?renderer=cpu")==data,key
            print("DRAWING SHAPES RESTART PASS: bytes identical after native server restart")
    print("DRAWINGS NATIVE PASS: real point/line/polygon GeoPackage EPSG:4326, strict invalid/stale, style WMS color, scoped native XYZ/cache, persisted restart")
