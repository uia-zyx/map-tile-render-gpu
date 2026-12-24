"""Native scoped data-library upload, actual XYZ composition and restart."""
import contextlib, io, json, os, pathlib, socket, subprocess, sys, tempfile, time
import urllib.error, urllib.request, urllib.parse
from PIL import Image

binary=pathlib.Path(sys.argv[1]).resolve()

def call(base, path, method="GET", body=None, raw=None):
    req=urllib.request.Request(base+path,method=method,
        data=raw if raw is not None else json.dumps(body).encode() if body is not None else None,
        headers={"Content-Type":"application/octet-stream" if raw is not None else "application/json"})
    try:
        with urllib.request.urlopen(req,timeout=60) as f:return f.status,f.read()
    except urllib.error.HTTPError as e:return e.code,e.read()

def ok(base,path,method="GET",body=None,raw=None):
    status,out=call(base,path,method,body,raw)
    assert status==200,(path,status,out[:400])
    return out

def upload(base,project,name,raw):
    return call(base,f"/api/projects/{project}/assets/import?"+urllib.parse.urlencode({"name":name}),"POST",raw=raw)

def center(data):
    return Image.open(io.BytesIO(data)).convert("RGBA").getpixel((128,128))

@contextlib.contextmanager
def renderer(root):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    url=f"http://127.0.0.1:{port}"
    env=dict(os.environ,MAP_BIND=f"127.0.0.1:{port}",MAP_CONFIG=str(root/"config.json"),
             MAP_RENDERER="cpu",MAP_AI_ENABLE="0",MAP_PROJECTS_DIR=str(root/"projects"),
             MAP_PATTERNS_DIR=str(root/"patterns"))
    env.pop("MAP_WEB_DIST",None)
    if os.environ.get("MAP_UPLOAD_WEB_DIST"):env["MAP_WEB_DIST"]=os.environ["MAP_UPLOAD_WEB_DIST"]
    proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(120):
            try:
                if call(url,"/healthz")[0]==200:break
            except OSError:pass
            time.sleep(.1)
        else:raise AssertionError("renderer readiness")
        yield url
    finally:
        proc.terminate()
        try:proc.wait(timeout=5)
        except subprocess.TimeoutExpired:proc.kill();proc.wait()

with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d)
    geom={"type":"FeatureCollection","features":[{"type":"Feature","properties":{"name":"shared"},"geometry":{"type":"Polygon","coordinates":[[[-20,-20],[20,-20],[20,20],[-20,20],[-20,-20]]]}}]}
    geo=json.dumps(geom).encode()
    (root/"base.geojson").write_bytes(geo)
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","layers":[{"id":"base","title":"Base","kind":"geojson","path":"base.geojson"}]}))
    tiff=root/"image.tif"
    subprocess.run(["gdal_create","-of","GTiff","-ot","Byte","-outsize","8","8","-bands","3","-burn","20","-burn","80","-burn","160","-a_srs","EPSG:4326","-a_ullr","-30","30","30","-30",str(tiff)],check=True)
    no_crs=root/"blank.tif"
    subprocess.run(["gdal_create","-of","GTiff","-outsize","8","8","-burn","90",str(no_crs)],check=True)
    tif=tiff.read_bytes()
    with renderer(root) as b:
        for project in ("a","b"):
            ok(b,f"/api/projects/{project}","POST",{"title":project,"clone_configured":False})
        assert upload(b,"missing","test.geojson",geo)[0]==404
        for name,data,expected in [("../bad.geojson",geo,415),("bad.zip",geo,415),("bad.tif",b"<VRTDataset/>",400),("bad.geojson",b"not geojson",400),("bad.geojson",b'{"type":"Point","coordinates":[100000,0]}',400),("blank.tif",no_crs.read_bytes(),400),("large.geojson",b"x"*(8*1024*1024+1),413)]:
            assert upload(b,"a",name,data)[0]==expected,(name,expected)
        assert json.loads(ok(b,"/api/projects/a/assets"))["assets"]==[]
        st,raw=upload(b,"a","parks.geojson",geo);assert st==200,raw
        vector=json.loads(raw);assert vector["created"] and vector["metadata"]["feature_count"]==1,vector
        duplicate=json.loads(upload(b,"a","parks.geojson",geo)[1]);assert not duplicate["created"] and duplicate["path"]==vector["path"]
        st,raw=upload(b,"a","image.tif",tif);assert st==200,raw
        raster=json.loads(raw);assert raster["metadata"]["width"]==8 and raster["metadata"]["bands"]==3,raster
        # Both datasets remain reusable in an empty project until explicit activation.
        assert json.loads(ok(b,"/api/projects/a"))["active"]["sources"]==[]
        assert len(json.loads(ok(b,"/api/projects/a/assets"))["assets"])==2
        assert json.loads(ok(b,"/api/projects/b/assets"))["assets"]==[]
        # Unsafe operator-installed symlink cannot turn the upload route into a
        # write into another project, even when both paths are under the root.
        other=root/"projects"/"b"/"assets"/"data"
        other.mkdir(parents=True,exist_ok=True)
        link=other/"uploads";link.symlink_to(root/"projects"/"a"/"assets"/"data"/"uploads",target_is_directory=True)
        assert upload(b,"b","forged.geojson",geo)[0]==409
        link.unlink()
        draft={"title":"Uploaded layers","sources":[{"kind":"asset","id":"parks","path":vector["path"]},{"kind":"asset","id":"image","path":raster["path"]}],"nodes":[
            {"kind":"layer","id":"photo","title":"Image","source_id":"image","style":{}},
            {"kind":"layer","id":"red","title":"Red","source_id":"parks","style":{"fill":[1,0,0,1]}},
            {"kind":"layer","id":"green","title":"Green","source_id":"parks","style":{"fill":[0,1,0,1]}}]}
        assert call(b,"/api/projects/b","PUT",draft)[0]==400
        ok(b,"/api/projects/a","PUT",draft)
        def tiles(url):
            return [ok(url,f"/api/projects/a/tiles/{layer}/0/0/0.png?renderer=cpu") for layer in ("photo","red","green")]
        before=tiles(b)
        assert center(before[0])==(20,80,160,255),center(before[0])
        assert center(before[1])==(255,0,0,255)
        assert center(before[2])==(0,255,0,255)
        composite_path="/api/projects/a/composite/0/0/0.png?layers=photo,red,green&renderer=cpu"
        composed=ok(b,composite_path)
        assert center(composed)==(0,255,0,255)
        outer=Image.open(io.BytesIO(composed)).convert("RGBA").getpixel((146,128))
        assert outer==(20,80,160,255),outer
        # New bytes with the same filename cannot replace the original asset.
        changed=json.dumps({"type":"Point","coordinates":[0,0]}).encode()
        st,raw=upload(b,"a","parks.geojson",changed);assert st==200,raw
        assert json.loads(raw)["path"]!=vector["path"]
        assert tiles(b)==before
        # A valid body larger than the generic JSON cap must still import.
        large_valid=json.dumps({"type":"Feature","properties":{"description":"x"*(300*1024)},"geometry":{"type":"Point","coordinates":[0,0]}}).encode()
        st,raw=upload(b,"a","large-valid.geojson",large_valid)
        assert st==200 and json.loads(raw)["size_bytes"]==len(large_valid),(st,raw[:200])
        # Count quota counts real stored uploads; duplicates remain usable.
        ok(b,"/api/projects/quota","POST",{"title":"Quota","clone_configured":False})
        tiny=b'{"type":"Point","coordinates":[0,0]}'
        for i in range(64):
            st,raw=upload(b,"quota",f"point-{i}.geojson",tiny)
            assert st==200 and json.loads(raw)["created"],(i,st,raw[:200])
        assert upload(b,"quota","point-64.geojson",tiny)[0]==409
        st,raw=upload(b,"quota","point-0.geojson",tiny)
        assert st==200 and not json.loads(raw)["created"]
        assert len(json.loads(ok(b,"/api/projects/quota/assets"))["assets"])==64
        if os.environ.get("MAP_UPLOAD_WEB_DIST"):
            from playwright.sync_api import sync_playwright
            out=pathlib.Path(os.environ["MAP_UPLOAD_SHOTS"]);out.mkdir(parents=True,exist_ok=True)
            ok(b,"/api/projects/ui","POST",{"title":"Библиотека данных","clone_configured":False})
            vector_file=root/"parks.geojson";vector_file.write_bytes(geo)
            with sync_playwright() as pw:
                browser=pw.chromium.launch(executable_path=os.environ.get("MAP_BROWSER_EXECUTABLE"),args=["--no-sandbox","--disable-dev-shm-usage"])
                page=browser.new_page(viewport={"width":1440,"height":900})
                errors=[];page.on("pageerror",lambda e:errors.append(str(e)))
                page.goto(b+"/?project=ui")
                page.get_by_role("button",name="Источники и группы").click(timeout=15000)
                modal=page.get_by_role("dialog",name="Редактор структуры проекта")
                modal.get_by_text("Загрузить данные в проект",exact=True).click()
                for file,layer in [(str(tiff),"image"),(str(vector_file),"parks")]:
                    modal.get_by_label("Файл данных проекта").set_input_files(file)
                    with page.expect_response(lambda r:"/assets/import?" in r.url and r.status==200,timeout=60000):
                        modal.get_by_role("button",name="Загрузить в библиотеку").click()
                    modal.get_by_role("status").wait_for()
                    modal.get_by_label("Алиас источника").fill(layer)
                    modal.get_by_role("button",name="Добавить источник",exact=True).click()
                    modal.get_by_label("Идентификатор узла").fill(layer)
                    modal.get_by_label("Название узла",exact=True).fill(layer)
                    modal.get_by_label("Источник слоя").select_option(layer)
                    modal.get_by_role("button",name="Добавить слой",exact=True).click()
                # Same uploaded source, two independently styled layers.
                modal.get_by_label("Идентификатор узла").fill("parks2")
                modal.get_by_label("Название узла",exact=True).fill("Парки 2")
                modal.get_by_label("Источник слоя").select_option("parks")
                modal.get_by_role("button",name="Добавить слой",exact=True).click()
                page.screenshot(path=str(out/"project-library-desktop.png"))
                modal.get_by_role("button",name="Активировать изменения").click()
                modal.wait_for(state="detached",timeout=60000)
                activated=json.loads(ok(b,"/api/projects/ui"))["active"]
                assert len(activated["sources"])==2 and len(activated["nodes"])==3
                assert activated["nodes"][1]["source_id"]==activated["nodes"][2]["source_id"]=="parks"
                assert not errors,errors
                page.close()
                page=browser.new_page(viewport={"width":390,"height":844},is_mobile=True,has_touch=True)
                page.goto(b+"/?project=ui")
                page.locator("#mobileToggle").click()
                page.get_by_role("button",name="Источники и группы").click()
                modal=page.get_by_role("dialog",name="Редактор структуры проекта")
                modal.get_by_text("Загрузить данные в проект",exact=True).click()
                assert page.evaluate("document.documentElement.scrollWidth===innerWidth")
                box=modal.bounding_box()
                assert box and box["x"]>=0 and box["x"]+box["width"]<=391 and box["height"]<=844,box
                page.screenshot(path=str(out/"project-library-mobile.png"))
                browser.close()
            print("Actual React desktop and mobile scoped upload, reused source/activation: OK")
    with renderer(root) as b:
        assert tiles(b)==before
        assert ok(b,composite_path)==composed
        assert len(json.loads(ok(b,"/api/projects/a/assets"))["assets"])==4
        assert json.loads(ok(b,"/api/projects/b/assets"))["assets"]==[]
    print("Native upload format, bounds, rejection, immutable storage, scoped reusable vector/raster tiles and restart: OK")
