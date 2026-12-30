"""Real upload endpoint: Shapefile ZIP with multiple layers, FlatGeobuf,
safe archive limits, typed field discovery, actual native render."""
import contextlib, hashlib, io, json, os, pathlib, shutil, socket, stat, subprocess, sys, tempfile, time, urllib.error, urllib.parse, urllib.request, zipfile
from PIL import Image

binary=pathlib.Path(sys.argv[1]).resolve()
def call(base, path, method="GET", body=None, raw=None):
    req=urllib.request.Request(base+path, method=method,
        data=raw if raw is not None else json.dumps(body).encode() if body is not None else None,
        headers={"Content-Type":"application/octet-stream" if raw is not None else "application/json"})
    try:
        with urllib.request.urlopen(req,timeout=90) as f:return f.status,f.read()
    except urllib.error.HTTPError as e:return e.code,e.read()
def ok(base,path,method="GET",body=None,raw=None):
    status,data=call(base,path,method,body,raw);assert status==200,(path,status,data[:500]);return data
def action(base,operation,raw,name,layer=None,project="a"):
    query={"name":name}
    if layer is not None:query["layer"]=layer
    return call(base,f"/api/projects/{project}/assets/{operation}?"+urllib.parse.urlencode(query),"POST",raw=raw)

@contextlib.contextmanager
def renderer(root):
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    url=f"http://127.0.0.1:{port}"
    env=dict(os.environ, MAP_BIND=f"127.0.0.1:{port}", MAP_CONFIG=str(root/"config.json"),
        MAP_RENDERER="cpu", MAP_AI_ENABLE="0", MAP_PROJECTS_DIR=str(root/"projects"),
        MAP_PATTERNS_DIR=str(root/"patterns"))
    env.pop("MAP_WEB_DIST",None)
    with (root/"renderer.log").open("a") as log:
        proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(160):
                try:
                    if call(url,"/healthz")[0]==200:break
                except OSError:pass
                if proc.poll() is not None:raise AssertionError("renderer exited")
                time.sleep(.1)
            else:raise AssertionError("renderer readiness")
            yield url
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()

def archive(entries):
    data=io.BytesIO()
    with zipfile.ZipFile(data,"w",compression=zipfile.ZIP_DEFLATED) as z:
        for name,raw in entries:z.writestr(name,raw)
    return data.getvalue()

with tempfile.TemporaryDirectory() as work:
    root=pathlib.Path(work);shapes=root/"shapes";shapes.mkdir()
    points={"type":"FeatureCollection","features":[
      {"type":"Feature","properties":{"name":"Точка","count":0,"active":False},"geometry":{"type":"Point","coordinates":[60,0]}},
      {"type":"Feature","properties":{"name":None,"count":3,"active":True},"geometry":{"type":"Point","coordinates":[62,0]}}]}
    polygon={"type":"FeatureCollection","features":[{"type":"Feature","properties":{"name":"Парк","count":2},
      "geometry":{"type":"Polygon","coordinates":[[[-20,-20],[20,-20],[20,20],[-20,20],[-20,-20]]]}}]}
    line={"type":"FeatureCollection","features":[{"type":"Feature","properties":{"name":"Река","count":0,"active":False},
      "geometry":{"type":"LineString","coordinates":[[-60,-20],[-60,20]]}}]}
    for stem,features in (("points",points),("parks",polygon),("line",line)):
        (root/(stem+".geojson")).write_text(json.dumps(features,ensure_ascii=False))
    for stem,crs in (("points","EPSG:4326"),("parks","EPSG:3857")):
        subprocess.run(["ogr2ogr","-f","ESRI Shapefile","-t_srs",crs,"-lco","ENCODING=UTF-8",str(shapes/(stem+".shp")),str(root/(stem+".geojson"))],check=True)
    subprocess.run(["ogr2ogr","-f","FlatGeobuf",str(root/"line.fgb"),str(root/"line.geojson")],check=True)
    entries=[(f.name,f.read_bytes()) for f in shapes.iterdir()]
    blob=archive(entries);fgb=(root/"line.fgb").read_bytes()
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","layers":[{"id":"base","title":"Base","kind":"geojson","path":"points.geojson"}]}))
    bad_zip=[
      archive([*entries,("../outside.prj",b"x")]),
      archive([(n,v) for n,v in entries if n!="parks.prj"]),
      archive([*entries,("POINTS.SHP",b"x")]),
      archive([*entries,("huge.dbf",b"X"*(32*1024*1024))]),
      archive([*entries,("foreign.vrt",b"<VRTDataset/>")]),
    ]
    si=zipfile.ZipInfo("symlink.prj");si.create_system=3;si.external_attr=(stat.S_IFLNK|0o777)<<16
    bad_zip.append(archive([*entries,(si,b"/etc/passwd")]))
    with renderer(root) as b:
        for project in ("a","b"):
            ok(b,f"/api/projects/{project}","POST",{"title":project,"clone_configured":False})
        for invalid in [b"not ZIP",*bad_zip]:
            assert action(b,"inspect",invalid,"x.zip")[0]==400
            assert action(b,"import",invalid,"x.zip",layer="points")[0]==400
        assert action(b,"inspect",fgb[:8],"x.fgb")[0]==400
        assert action(b,"import",blob,"x.zip",layer="unknown")[0]==400
        assert json.loads(ok(b,"/api/projects/a/assets"))["assets"]==[]
        st,out=action(b,"inspect",blob,"survey.zip");assert st==200,(st,out)
        cat=json.loads(out);by={x["name"]:x for x in cat["layers"]}
        assert set(by)=={"parks","points"} and by["parks"]["source_epsg"]==3857 and by["points"]["source_epsg"]==4326 and cat["unsupported_layers"]==0,cat
        assert {f["name"] for f in by["points"]["fields"]}=={"name","count","active"},cat
        st,out=action(b,"inspect",fgb,"line.fgb");assert st==200,(st,out)
        ff=json.loads(out)["layers"][0];assert ff["geometry_type"]=="LINESTRING" and ff["source_epsg"]==4326 and {x["name"] for x in ff["fields"]}=={"name","count","active"},ff
        assets={}
        for name,raw,fmt,layer in [("points",blob,"survey.zip","points"),("parks",blob,"survey.zip","parks"),("line",fgb,"line.fgb",ff["name"])]:
            st,out=action(b,"import",raw,fmt,layer);assert st==200,(st,out)
            meta=json.loads(out);assets[name]=meta["path"];assert meta["metadata"]["imported_from"]["source_sha256"]==hashlib.sha256(raw).hexdigest() and meta["metadata"]["imported_from"]["format"]==("flatgeobuf" if name=="line" else "shapefile_zip")
            st,repeat=action(b,"import",raw,fmt,layer);assert st==200 and json.loads(repeat)["path"]==meta["path"] and not json.loads(repeat)["created"]
        stored=root/"projects/a/assets"
        pix=json.loads((stored/assets["points"]).read_bytes())["features"]
        assert pix[0]["properties"]["name"]=="Точка" and pix[0]["properties"]["count"]==0,pix
        assert pix[1]["properties"]["name"] is None,pix
        river=json.loads((stored/assets["line"]).read_bytes())["features"][0]["properties"]
        assert river["count"]==0 and river["active"] is False and river["name"]=="Река",river
        assert not list(stored.rglob("*.zip")) and not list(stored.rglob("*.fgb"))
        assert json.loads(ok(b,"/api/projects/b/assets"))["assets"]==[]
        draft={"title":"Imported vector sources","sources":[{"kind":"asset","id":name,"path":path}for name,path in assets.items()],
          "nodes":[{"kind":"layer","id":"parks","title":"Parks","source_id":"parks","style":{"fill":[0,1,0,1]}},
          {"kind":"layer","id":"points","title":"Points","source_id":"points","style":{"point":[1,0,0,1],"radius":4}},
          {"kind":"layer","id":"line","title":"Line","source_id":"line","style":{"stroke":[0,0,1,1],"width":2}}]}
        assert call(b,"/api/projects/b","PUT",draft)[0]==400
        ok(b,"/api/projects/a","PUT",draft)
        tile="/api/projects/a/composite/0/0/0.png?layers=parks,points,line&renderer=cpu"
        before=ok(b,tile);image=Image.open(io.BytesIO(before)).convert("RGBA")
        assert image.getpixel((128,128))==(0,255,0,255) and image.getpixel((170,128))==(255,0,0,255)
        assert any(p==(0,0,255,255) for p in image.getdata()),"missing line pixels"
    with renderer(root) as b:assert ok(b,tile)==before
    print("ACTUAL_VECTOR_FILE_IMPORT_PASS Shapefile ZIP multi-layer, FlatGeobuf, fields, typed values, CRS, rejection and native restart")
