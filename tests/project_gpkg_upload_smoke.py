"""Actual GDAL vector GeoPackage import, normalized source and restart smoke."""
import contextlib
import hashlib
import io
import json
import os
import pathlib
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

from PIL import Image

binary = pathlib.Path(sys.argv[1]).resolve()

def call(base, path, method="GET", body=None, raw=None):
    req = urllib.request.Request(base + path, method=method,
        data=raw if raw is not None else json.dumps(body).encode() if body is not None else None,
        headers={"Content-Type": "application/octet-stream" if raw is not None else "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=90) as f:
            return f.status, f.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()

def ok(base, path, method="GET", body=None, raw=None):
    status, data = call(base, path, method, body, raw)
    assert status == 200, (path, status, data[:400])
    return data

def action(base, project, operation, raw, name="multi.gpkg", layer=None):
    query = {"name": name}
    if layer is not None:
        query["layer"] = layer
    return call(base, f"/api/projects/{project}/assets/{operation}?" + urllib.parse.urlencode(query), "POST", raw=raw)

@contextlib.contextmanager
def renderer(root):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    url = f"http://127.0.0.1:{port}"
    env = dict(os.environ, MAP_BIND=f"127.0.0.1:{port}", MAP_CONFIG=str(root/"config.json"),
        MAP_RENDERER="cpu", MAP_AI_ENABLE="0", MAP_PROJECTS_DIR=str(root/"projects"),
        MAP_PATTERNS_DIR=str(root/"patterns"), RUST_LOG="map_tile_render_gpu::project=debug")
    env.pop("MAP_WEB_DIST", None)
    if os.environ.get("MAP_GPKG_WEB_DIST"):
        env["MAP_WEB_DIST"] = os.environ["MAP_GPKG_WEB_DIST"]
    log=(root/"renderer.log").open("a")
    proc = subprocess.Popen([str(binary)], cwd=root, env=env, stdout=log, stderr=log)
    try:
        for _ in range(120):
            try:
                if call(url, "/healthz")[0] == 200:
                    break
            except OSError:
                pass
            time.sleep(.1)
        else:
            raise AssertionError("renderer readiness")
        yield url
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
        log.close()

def make_layer(root, target, name, geometry, crs, append=False, properties=None):
    source = root/"input.geojson"
    source.write_text(json.dumps({"type":"FeatureCollection","features":[{
        "type":"Feature","properties":properties or {"name":"verified"},
        "geometry":geometry}]}, ensure_ascii=False))
    args = ["ogr2ogr", "-f", "GPKG", "-nln", name, "-t_srs", crs]
    if append:
        args += ["-update"]
    subprocess.run(args + [str(target), str(source)], check=True)

def mutate_copy(original, destination, sql):
    shutil.copyfile(original, destination)
    with sqlite3.connect(destination) as db:
        db.executescript(sql)
    return destination.read_bytes()

def picture(data):
    return Image.open(io.BytesIO(data)).convert("RGBA")

with tempfile.TemporaryDirectory() as work:
    root = pathlib.Path(work)
    polygon = {"type":"Polygon","coordinates":[[[-20,-20],[20,-20],[20,20],[-20,20],[-20,-20]]]}
    point = {"type":"Point","coordinates":[60,0]}
    (root/"base.geojson").write_text(json.dumps(point))
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","layers":[{"id":"base","title":"Base","kind":"geojson","path":"base.geojson"}]}))
    gpkg = root/"multi.gpkg"
    make_layer(root, gpkg, "parks 3857", polygon, "EPSG:3857")
    make_layer(root, gpkg, "Точки", point, "EPSG:4326", append=True)
    data = gpkg.read_bytes()
    source_digest = hashlib.sha256(data).hexdigest()
    bad_view = mutate_copy(gpkg, root/"view.gpkg", 'CREATE VIEW forbidden_view AS SELECT * FROM "parks 3857";')
    bad_virtual = mutate_copy(gpkg, root/"virtual.gpkg", "CREATE VIRTUAL TABLE forbidden_fts USING fts5(value);")
    bad_extension = mutate_copy(gpkg, root/"extension.gpkg", "INSERT INTO gpkg_extensions VALUES(NULL,NULL,'bad_extension','https://invalid.example','read-write');")
    bad_generated = mutate_copy(gpkg, root/"generated.gpkg", 'ALTER TABLE "parks 3857" ADD COLUMN generated TEXT GENERATED ALWAYS AS (upper(name)) VIRTUAL;')
    bad_grid = mutate_copy(gpkg, root/"grid.gpkg", "UPDATE gpkg_spatial_ref_sys SET definition=definition || ' +nadgrids=/tmp/nonexistent.grid' WHERE srs_id=3857;")
    unsupported = mutate_copy(gpkg, root/"unknown-crs.gpkg", 'UPDATE gpkg_contents SET srs_id=0 WHERE table_name="parks 3857"; UPDATE gpkg_geometry_columns SET srs_id=0 WHERE table_name="parks 3857";')
    wrong_type = mutate_copy(gpkg, root/"wrong-type.gpkg", 'UPDATE gpkg_geometry_columns SET geometry_type_name="POINT" WHERE table_name="parks 3857";')
    invalid_epsg = mutate_copy(gpkg, root/"invalid-epsg.gpkg", 'UPDATE gpkg_spatial_ref_sys SET organization_coordsys_id=999999 WHERE srs_id=3857;')
    # A compact 100001-feature layer with null geometries remains below the
    # GeoJSON byte cap, so rejection tests the feature cap instead of bytes.
    count_source=root/"too-many.geojson"
    with count_source.open("w") as f:
        f.write('{"type":"FeatureCollection","features":[')
        one=json.dumps({"type":"Feature","properties":{},"geometry":point},separators=(",",":"))
        null='{"type":"Feature","properties":{},"geometry":null}'
        f.write(one+(","+null)*100000+"]}")
    count_gpkg=root/"too-many.gpkg"
    subprocess.run(["ogr2ogr","-f","GPKG","-nln","over_count","-nlt","POINT","-lco","SPATIAL_INDEX=NO",
        str(count_gpkg),str(count_source)],check=True)
    converted=subprocess.check_output(["ogr2ogr","-f","GeoJSON","-if","GPKG","-s_srs","EPSG:4326","-t_srs","EPSG:4326",
        "-lco","RFC7946=YES","-nomd","-noNativeData","-nln","data","-limit","100001","/vsistdout/",str(count_gpkg),"over_count"],env=dict(os.environ,OGR2OGR_USE_ARROW_API="NO"))
    assert len(converted)<8*1024*1024 and len(json.loads(converted)["features"])==100001, len(converted)
    del converted
    missing_column=mutate_copy(count_gpkg,root/"missing-column.gpkg","UPDATE gpkg_geometry_columns SET column_name='missing_geometry';")
    # A real GeoPackage with one enormous text attribute whose GeoJSON exceeds
    # the normalized binary budget. No truncated or partial upload is accepted.
    large_gpkg=root/"large.gpkg"
    make_layer(root, large_gpkg,"big",point,"EPSG:4326",properties={"value":"x"*(8*1024*1024+100)})
    assert large_gpkg.stat().st_size < 32*1024*1024
    with renderer(root) as b:
        for project in ("a","b"):
            ok(b, f"/api/projects/{project}", "POST", {"title":project,"clone_configured":False})
        assert action(b,"missing","inspect",data)[0]==404
        assert action(b,"a","inspect",data,name="multi.geojson")[0]==400
        assert action(b,"a","inspect",data,name="../multi.gpkg")[0]==415
        for bad in (b"not SQLite",data[:100],bad_view,bad_virtual,bad_extension,bad_generated,bad_grid,missing_column):
            assert action(b,"a","inspect",bad)[0]==400
            assert action(b,"a","import",bad,layer="parks 3857")[0]==400
        assert action(b,"a","inspect",b"x"*(32*1024*1024+1))[0]==413
        assert action(b,"a","import",b"x"*(32*1024*1024+1),layer="parks 3857")[0]==413
        status,out = action(b,"a","inspect",data)
        assert status==200, (status,out)
        catalog=json.loads(out)
        assert catalog=={"layers":[{"name":"parks 3857","geometry_type":"POLYGON","source_epsg":3857},
            {"name":"Точки","geometry_type":"POINT","source_epsg":4326}],"unsupported_layers":0}, catalog
        status,out=action(b,"a","inspect",unsupported)
        assert status==200 and json.loads(out)["unsupported_layers"]==1, (status,out)
        assert action(b,"a","import",unsupported,layer="parks 3857")[0]==400
        assert action(b,"a","import",invalid_epsg,layer="parks 3857")[0]==400
        assert action(b,"a","import",wrong_type,layer="parks 3857")[0]==400
        count_data=count_gpkg.read_bytes()
        assert action(b,"a","inspect",count_data)[0]==200
        assert action(b,"a","import",count_data,layer="over_count")[0]==400
        assert "too many features" in (root/"renderer.log").read_text(), "feature budget must be the actual rejection"
        for bad_name in (None, "", "-sql", "parks", "roads", "parks 3857; DROP TABLE gpkg_contents"):
            assert action(b,"a","import",data,layer=bad_name)[0]==400, bad_name
        assert action(b,"a","import",large_gpkg.read_bytes(),layer="big")[0]==400
        assert "GeoPackage command output exceeds limit" in (root/"renderer.log").read_text(), "converted byte budget must be the actual rejection"
        assert json.loads(ok(b,"/api/projects/a/assets"))["assets"]==[]
        st,out=action(b,"a","import",data,layer="parks 3857")
        assert st==200, (st,out)
        poly=json.loads(out)
        assert poly["created"] and poly["path"].endswith(".geojson")
        meta=poly["metadata"]
        assert meta["kind"]=="vector" and meta["feature_count"]==1 and meta["crs"]=="EPSG:4326", meta
        assert meta["imported_from"]=={"format":"geopackage","layer":"parks 3857","source_crs":"EPSG:3857","source_sha256":source_digest}
        st,out=action(b,"a","import",data,layer="parks 3857")
        assert st==200 and not json.loads(out)["created"] and json.loads(out)["path"]==poly["path"], (st,out)
        st,out=action(b,"a","import",data,layer="Точки")
        assert st==200, (st,out)
        points=json.loads(out)
        assert points["created"] and points["path"]!=poly["path"]
        asset_root=root/"projects"/"a"/"assets"
        stored=json.loads((asset_root/poly["path"]).read_bytes())
        assert not stored.get("crs")
        assert stored["map_tile_import"]==meta["imported_from"]
        ring=stored["features"][0]["geometry"]["coordinates"][0]
        assert all(abs(abs(c[0])-20)<1e-6 and abs(abs(c[1])-20)<1e-6 for c in ring), ring
        assert not list(asset_root.rglob("*.gpkg"))
        assert json.loads(ok(b,"/api/projects/a"))["active"]["sources"]==[]
        assert len(json.loads(ok(b,"/api/projects/a/assets"))["assets"])==2
        assert json.loads(ok(b,"/api/projects/b/assets"))["assets"]==[]
        draft={"title":"Selected layers","sources":[{"kind":"asset","id":"parks","path":poly["path"]},
            {"kind":"asset","id":"site","path":points["path"]}],"nodes":[
            {"kind":"layer","id":"parks","title":"Parks","source_id":"parks","style":{"fill":[0,1,0,1]}},
            {"kind":"layer","id":"site","title":"Site","source_id":"site","style":{"point":[1,0,0,1],"radius":4}}]}
        assert call(b,"/api/projects/b","PUT",draft)[0]==400
        ok(b,"/api/projects/a","PUT",draft)
        tile_path="/api/projects/a/composite/0/0/0.png?layers=parks,site&renderer=cpu"
        before=ok(b,tile_path)
        assert picture(before).getpixel((128,128))==(0,255,0,255)
        assert picture(before).getpixel((170,128))==(255,0,0,255), picture(before).getpixel((170,128))
        # A non-GeoPackage upload cannot be switched to a query-injected layer.
        assert action(b,"a","import",b'{"type":"Point","coordinates":[0,0]}',name="point.geojson",layer="foo")[0]==400
        if os.environ.get("MAP_GPKG_WEB_DIST"):
            from playwright.sync_api import sync_playwright
            outdir=pathlib.Path(os.environ["MAP_GPKG_SHOTS"])
            outdir.mkdir(parents=True,exist_ok=True)
            ok(b,"/api/projects/ui","POST",{"title":"GeoPackage","clone_configured":False})
            with sync_playwright() as pw:
                browser=pw.chromium.launch(executable_path=os.environ.get("MAP_BROWSER_EXECUTABLE"),args=["--no-sandbox","--disable-dev-shm-usage"])
                for width,height,mobile in ((1440,900,False),(390,844,True)):
                    page=browser.new_page(viewport={"width":width,"height":height},is_mobile=mobile,has_touch=mobile)
                    errors=[]
                    page.on("pageerror",lambda e: errors.append(str(e)))
                    page.goto(b+"/?project=ui")
                    if mobile: page.locator("#mobileToggle").click()
                    page.get_by_role("button",name="Источники и группы").click(timeout=15000)
                    modal=page.get_by_role("dialog",name="Редактор структуры проекта")
                    modal.get_by_text("Загрузить данные в проект",exact=True).click()
                    modal.get_by_label("Файл данных проекта").set_input_files(str(gpkg))
                    with page.expect_response(lambda r:"/assets/inspect?" in r.url and r.status==200,timeout=60000):
                        modal.get_by_role("button",name="Найти векторные слои").click()
                    select=modal.get_by_label("Векторный слой GeoPackage")
                    select.wait_for()
                    assert modal.get_by_role("button",name="Загрузить в библиотеку").is_disabled()
                    assert select.locator("option").count()==3
                    select.select_option("parks 3857")
                    page.screenshot(path=str(outdir/f"gpkg-select-{width}.png"))
                    with page.expect_response(lambda r:"/assets/import?" in r.url and r.status==200,timeout=60000):
                        modal.get_by_role("button",name="Загрузить в библиотеку").click()
                    modal.locator("p[role=status]").wait_for()
                    assert "EPSG:3857 → WGS84" in modal.locator("p[role=status]").inner_text()
                    assert select.count()==1 # same container remains ready for another layer
                    if not mobile:
                        modal.get_by_label("Алиас источника").fill("parks")
                        modal.get_by_role("button",name="Добавить источник",exact=True).click()
                        modal.get_by_label("Идентификатор узла").fill("parks")
                        modal.get_by_label("Название узла",exact=True).fill("Parks")
                        modal.get_by_label("Источник слоя").select_option("parks")
                        modal.get_by_role("button",name="Добавить слой",exact=True).click()
                        select.select_option("Точки")
                        with page.expect_response(lambda r:"/assets/import?" in r.url and r.status==200,timeout=60000):
                            modal.get_by_role("button",name="Загрузить в библиотеку").click()
                        assert "Точки" in modal.locator("p[role=status]").inner_text()
                        page.screenshot(path=str(outdir/f"gpkg-import-{width}.png"))
                        modal.get_by_role("button",name="Активировать изменения").click()
                        modal.wait_for(state="detached",timeout=60000)
                        active=json.loads(ok(b,"/api/projects/ui"))["active"]
                        assert len(active["sources"])==1 and len(active["nodes"])==1
                    assert page.evaluate("document.documentElement.scrollWidth===innerWidth")
                    assert not errors,errors
                    page.close()
                browser.close()
            print("Actual React desktop/mobile GeoPackage layer picker, selection/import and activation: OK")
    with renderer(root) as b:
        assert ok(b,tile_path)==before
        assert len(json.loads(ok(b,"/api/projects/a/assets"))["assets"])==2
        assert json.loads(ok(b,"/api/projects/b/assets"))["assets"]==[]
    print("Actual GDAL GeoPackage selected layer, EPSG:3857 transformation, bounded conversion/rejections, render and restart: OK")
