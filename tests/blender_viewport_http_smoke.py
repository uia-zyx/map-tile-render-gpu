"""One real Blender render for a non-square georeferenced viewport.
Usage: python3 tests/blender_viewport_http_smoke.py BIN OUT [BLENDER]
No network/user data. Requires Blender, GDAL, Pillow. CPU is tested explicitly.
"""
import json, math, os, socket, struct, subprocess, sys, time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen, Request
from urllib.error import HTTPError
from PIL import Image

binary,out=(Path(p).resolve() for p in sys.argv[1:3])
blender=Path(sys.argv[3] if len(sys.argv)>3 else "/usr/bin/blender").resolve()
out.mkdir(parents=True,exist_ok=True)
def write(path,value):path.write_text(json.dumps(value),encoding="utf-8")
def lonlat(x,y):return [math.degrees(x/6378137),math.degrees(math.atan(math.sinh(y/6378137)))]
def box(a,b,c,d,props):
    ring=[lonlat(x,y) for x,y in [(a,b),(c,b),(c,d),(a,d),(a,b)]]
    return {"type":"Feature","properties":props,"geometry":{"type":"Polygon","coordinates":[ring]}}
# Three separated areas make the affine check compare independent centers.
features=[box(-140,-100,-90,-50,{"height":8}),box(50,30,110,80,{"height":10}),box(-10,-190,30,-140,{"height":6})]
write(out/"scene.geojson",{"type":"FeatureCollection","features":features})
write(out/"config.json",{"renderer":"cpu","view":{"lon":0,"lat":0,"zoom":17},"layers":[{"id":"buildings","title":"Synthetic buildings","kind":"geojson","path":"scene.geojson","visible":True,"style":{"fill":[.8,.12,.08,1],"generalize":False,"scene3d":{"role":"building","source_detail":True}}}]})
subprocess.run(["gdal_create","-q","-of","GTiff","-ot","Float32","-outsize","128","128","-burn","100","-a_srs","EPSG:4326","-a_ullr","-.03",".03",".03","-.03",str(out/"dem.tif")],check=True)
write(out/"dem-registry.json",[{"id":"fixture","title":"Synthetic DTM","path":"dem.tif","target_epsg":32631,"units":"metres","surface_kind":"dtm"}])
with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
env.update(MAP_CONFIG=str(out/"config.json"),MAP_DEM_CONFIG=str(out/"dem-registry.json"),MAP_RENDERER="cpu",MAP_OBLIQUE_BACKEND="cpu",MAP_BIND=f"127.0.0.1:{port}",MAP_PROJECTS_DIR=str(out/"projects"),MAP_AI_ENABLE="0",MAP_LOG_LEVEL="debug",MAP_LOG_FORMAT="json",MAP_DISK_TILE_CACHE_MODE="off",MAP_REQUIRE_HARDWARE_GPU="0",MAP_BLENDER_ENABLE="1",MAP_BLENDER_DEVICE="cpu",MAP_BLENDER_EXECUTABLE=str(blender),MAP_BLENDER_TIMEOUT_SECS="180",TMPDIR=str(out))
if os.environ.get("MAP_TEST_WEB_DIST"):env["MAP_WEB_DIST"]=os.environ["MAP_TEST_WEB_DIST"]
base=f"http://127.0.0.1:{port}"
z=17; step=2*20037508.342789244/(256*2**z)
bbox=[-300*step,-290*step,320*step,210*step]; dimensions=[620,500]
params={"dem":"registry:fixture","renderer":"cycles","blender_samples":4,"sensor":"none","lighting":"day","tilt":0,"azimuth":135,"layers":"buildings","viewport_bbox":",".join(map(str,bbox)),"viewport_width":dimensions[0],"viewport_height":dimensions[1]}
url=base+f"/viewport3d/{z}?"+urlencode(params)
results={}
with (out/"server.log").open("wb") as log:
    proc=subprocess.Popen([str(binary)],cwd=out,env=env,stdout=log,stderr=subprocess.STDOUT)
    try:
        for i in range(500):
            assert proc.poll() is None
            try:
                with urlopen(base+"/healthz",timeout=1) as r:
                    if json.load(r)["status"]=="ok":break
            except OSError:pass
            time.sleep(.1)
        else:raise AssertionError("renderer not ready")
        for label in ["first","repeat"]:
            start=time.monotonic()
            with urlopen(url,timeout=240) as r:
                raw=r.read();headers={k.lower():v for k,v in r.headers.items()}
                assert r.status==200 and struct.unpack(">II",raw[16:24])==tuple(dimensions),(r.status,headers)
                assert headers["x-map-3d-render-mode"]=="viewport" and headers["x-map-3d-device"]=="cpu",headers
                assert headers["x-map-3d-cache"]==("rendered" if label=="first" else "hit"),headers
                assert list(map(float,headers["x-map-3d-viewport-bbox"].split(",")))==bbox
                (out/f"{label}.png").write_bytes(raw)
                results[label]={"seconds":time.monotonic()-start,"headers":headers}
        assert (out/"first.png").read_bytes()==(out/"repeat.png").read_bytes()
        img=Image.open(out/"first.png").convert("RGB")
        # A red building at each measured projected center should differ
        # strongly from adjacent flat terrain; this checks axis orientation.
        for x,y in [(-115,-75),(80,55),(10,-165)]:
            px=(x-bbox[0])/(bbox[2]-bbox[0])*dimensions[0]
            py=(bbox[3]-y)/(bbox[3]-bbox[1])*dimensions[1]
            colors=[img.getpixel((round(px)+dx,round(py)+dy)) for dx in range(-4,5) for dy in range(-4,5)]
            assert any(r>g*1.25 and r>b*1.25 for r,g,b in colors),(x,y,px,py,colors)
        for key,extra in [("bad_bbox",{"viewport_bbox":"0,0,0,1"}),("bad_size",{"viewport_width":"4097"}),("wrong_engine",{"renderer":"raster"})]:
            try:urlopen(base+f"/viewport3d/{z}?"+urlencode(dict(params,**extra)),timeout=30)
            except HTTPError as e:assert e.code==400,(key,e.code,e.read())
            else:raise AssertionError(key)
        write(out/"metrics.json",results)
        if os.environ.get("MAP_TEST_WEB_DIST"):
            from playwright.sync_api import sync_playwright
            scope="/api/projects/viewport-fixture"
            request=Request(base+scope,data=json.dumps({"title":"Viewport fixture","clone_configured":True}).encode(),headers={"Content-Type":"application/json","Origin":base},method="POST")
            with urlopen(request,timeout=30) as r:assert r.status in (200,201)
            with sync_playwright() as pw:
                browser=pw.chromium.launch(executable_path=os.environ.get("MAP_CHROMIUM","/usr/bin/chromium"),args=["--no-sandbox","--disable-dev-shm-usage","--use-angle=swiftshader","--enable-unsafe-swiftshader"])
                page=browser.new_page(viewport={"width":1200,"height":800},locale="ru-RU")
                requests=[];errors=[]
                page.on("request",lambda req:requests.append(req.url))
                page.on("pageerror",lambda e:errors.append(str(e)))
                page.goto(base+"/studio?project=viewport-fixture",wait_until="domcontentloaded")
                page.locator("#health[data-status=ok]").wait_for(timeout=90000)
                page.get_by_title("3D-тайлы",exact=True).click()
                page.get_by_label("Редактор камеры и рендера",exact=True).click()
                area=page.get_by_label("Область рендера",exact=True)
                area.wait_for(timeout=90000)
                editor=page.locator(".oblique-control-menu").inner_text()
                assert "cpu-reference" not in editor and "Blender Cycles · CPU" in editor,editor
                area.select_option("viewport")
                ready=page.get_by_text("Весь экран · готово",exact=False)
                ready.wait_for(timeout=240000)
                page.get_by_text("3D · Cycles · CPU",exact=True).wait_for(timeout=10000)
                view_requests=[(i,u) for i,u in enumerate(requests) if "/viewport3d/" in u]
                assert view_requests,requests
                first=view_requests[0][0]
                assert not any("/tiles3d/" in u and not u.endswith("/capabilities") for u in requests[first:]),requests[first:]
                assert not errors,errors
                page.screenshot(path=str(out/"viewport-browser-editor.png"))
                page.get_by_label("Редактор камеры и рендера",exact=True).click()
                page.locator("footer.statusbar").get_by_text("3D · Весь экран · PNG",exact=False).wait_for(timeout=10000)
                page.wait_for_timeout(500)
                page.screenshot(path=str(out/"viewport-browser.png"))
                page.locator(".map-canvas").screenshot(path=str(out/"viewport-map.png"))
                shot=Image.open(out/"viewport-map.png").convert("RGB")
                assert sum(r>g*1.25 and r>b*1.25 for r,g,b in shot.getdata())>20,"rendered map image missing colored building pixels"
                chip=page.locator(".viewport-render-chip")
                chip.get_by_role("button",name="Повторить").click()
                chip.get_by_text("Рендер всего экрана…",exact=False).wait_for(timeout=10000)
                chip.get_by_role("button",name="Отмена").click()
                chip.get_by_text("Кадр отменён",exact=False).wait_for(timeout=10000)
                assert not any("/tiles3d/" in u and not u.endswith("/capabilities") for u in requests[first:]),requests[first:]
                results["browser"]={"viewport_requests":len(view_requests),"tile_requests_after_viewport":0,"page_errors":errors,"screenshot":"viewport-browser.png","cancelled":True,"map_pixels_verified":True}
                browser.close()
    finally:
        proc.terminate();proc.wait(timeout=15)
write(out/"metrics.json",results)
print(json.dumps(results,indent=2))
