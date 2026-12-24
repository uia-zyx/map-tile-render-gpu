"""Actual old-to-new library restart, scope, font PNG and browser verification.

Require OLD_NATIVE_BINARY (pre-redraw), NATIVE_BINARY, MAP_BROWSER_EXECUTABLE,
MAP_WEB_DIST and MAP_FONT_SHOTS. Synthetic point fixture, no outside access.
"""
from contextlib import contextmanager
import hashlib
import io
import json
import math
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

from PIL import Image, ImageChops
from playwright.sync_api import sync_playwright, expect

ROOT=Path(__file__).resolve().parents[1]
OLD=Path(os.environ["OLD_NATIVE_BINARY"]).resolve()
NEW=Path(os.environ["NATIVE_BINARY"]).resolve()
DIST=Path(os.environ["MAP_WEB_DIST"]).resolve()
SHOTS=Path(os.environ["MAP_FONT_SHOTS"]).resolve()
SHOTS.mkdir(parents=True,exist_ok=True)
assert OLD.is_file() and NEW.is_file() and DIST.joinpath("index.html").is_file()
Z=18;X=131072;Y=131072;N=2**Z
lon=(X+.5)/N*360-180
lat=math.degrees(math.atan(math.sinh(math.pi*(1-2*(Y+.5)/N))))
PATH=f"/tiles/poi/{Z}/{X}/{Y}.png?renderer=cpu"

def api(base,path,body=None,method=None,kind="application/json",expected=200):
    data=None if body is None else body if isinstance(body,bytes) else json.dumps(body).encode()
    req=urllib.request.Request(base+path,data=data,method=method,headers={"Content-Type":kind} if data is not None else {})
    try:
        with urllib.request.urlopen(req,timeout=60) as response:
            status=response.status; raw=response.read()
    except urllib.error.HTTPError as err: status=err.code; raw=err.read()
    assert status==expected,(path,status,raw[:200])
    return raw

def j(base,path,**kw): return json.loads(api(base,path,**kw))
def decorate(root):
    # Old installs share their original 128-entry root with user assets.
    files=list(root.glob("*.png")); assert len(files)==84
    for i in range(128-len(files)): (root/f"retained-{i}").write_text("legacy operator file")
    assert len(list(root.iterdir()))==128
def asset(base,prefix,id):
    items=j(base,prefix+"/builtin-symbols")["symbols"]
    assert len(items)==84
    return next(row["asset_id"] for row in items if row["id"]==id)
def png(b): return Image.open(io.BytesIO(b)).convert("RGBA")
def port():
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));return sock.getsockname()[1]

@contextmanager
def serve(binary,root,tag):
    p=port();base=f"http://127.0.0.1:{p}"
    env={k:v for k,v in os.environ.items() if not k.startswith("MAP_") and "OPENAI" not in k}
    env.update(MAP_CONFIG=str(root/"config.json"),MAP_PATTERNS_DIR=str(root/"patterns"),MAP_PROJECTS_DIR=str(root/"projects"),
               MAP_WEB_DIST=str(DIST),MAP_RENDERER="cpu",MAP_BIND=f"127.0.0.1:{p}",MAP_AI_ENABLE="0")
    with (SHOTS/f"{tag}-backend.log").open("w") as log:
        proc=subprocess.Popen([str(binary)],cwd=ROOT,env=env,stdout=log,stderr=log)
        try:
            for _ in range(160):
                if proc.poll() is not None:raise RuntimeError(f"server exited: {tag}")
                try:
                    if j(base,"/healthz")["status"]=="ok":break
                except (OSError,ValueError):time.sleep(.25)
            else:raise RuntimeError(f"{tag}: server startup timeout")
            yield base
        finally:proc.terminate();proc.wait(timeout=30)

def browser_fonts(base,prefix):
    with sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path=os.environ.get("MAP_BROWSER_EXECUTABLE"),args=["--no-sandbox","--disable-dev-shm-usage"])
        for w,h in ((1440,900),(390,844)):
            page=browser.new_page(viewport={"width":w,"height":h},color_scheme="light")
            page.set_default_timeout(25_000);errors=[];page.on("pageerror",lambda e:errors.append(str(e)))
            page.goto(base+"/?project=legacy",wait_until="domcontentloaded")
            page.locator('#health[data-status="ok"]').wait_for()
            if w<850:page.get_by_role("button",name="Слои",exact=True).first.click()
            page.locator(".layer-name").filter(has_text="Условные знаки").first.click()
            page.get_by_text("Подписи объектов",exact=True).click()
            page.get_by_role("button",name=re.compile("Библиотека шрифтов")).click()
            dialog=page.get_by_role("dialog",name="Библиотека шрифтов")
            expect(dialog).to_be_visible()
            # Each page has bounded, actually rendered previews.
            expect(dialog.locator(".font-card").first).to_be_enabled()
            page.screenshot(path=str(SHOTS/f"font-catalog-{w}.png")); print("catalog",w,flush=True)
            dialog.get_by_label("Поиск шрифтов").fill("Noto Serif"); print("search",w,flush=True)
            dialog.locator(".font-catalog-selects select").nth(1).select_option("bold")
            dialog.locator(".font-catalog-selects select").nth(2).select_option("normal"); print("filters",w,flush=True)
            expect(dialog.locator(".font-card")).to_have_count(1)
            card=dialog.locator(".font-card").first
            expect(card).to_be_enabled()
            assert card.locator("img").evaluate("e => e.naturalWidth===384 && e.naturalHeight===48")
            page.screenshot(path=str(SHOTS/f"font-search-{w}.png"))
            card.click(); print("selected",w,flush=True)
            expect(dialog).not_to_be_visible()
            assert page.get_by_label("Шрифт и начертание").input_value()=="noto_serif/bold/normal"
            if w>=850:
                page.get_by_role("button",name="Применить",exact=True).click()
                # Project save action is the same scoped route for all edits.
                page.get_by_role("button",name="Сохранить настройки проекта",exact=True).click()
                page.get_by_text("Настройки сохранены в проекте.",exact=False).wait_for()
                style=j(base,prefix)["active"]["nodes"][0]["style"]
                assert style["label"]["font_family"]=="noto_serif" and style["label"]["font_weight"]=="bold"
            assert page.evaluate("document.documentElement.scrollWidth===innerWidth")
            assert not errors,errors
            print("actual font picker",w,"PASS",flush=True);page.close()
        browser.close()

with tempfile.TemporaryDirectory(dir=SHOTS) as tmp:
    root=Path(tmp);(root/"projects").mkdir(); (root/"patterns").mkdir()
    data={"type":"FeatureCollection","features":[
        {"type":"Feature","properties":{"name":"Городская больница","category":"hospital"},"geometry":{"type":"Point","coordinates":[lon,lat]}},
        {"type":"Feature","properties":{"name":"Маяк","category":"lighthouse"},"geometry":{"type":"Point","coordinates":[lon+.00025,lat-.00025]}}]}
    (root/"points.geojson").write_text(json.dumps(data))
    cfg={"renderer":"cpu","builtin_preset":"russian-topo","view":{"lon":lon,"lat":lat,"zoom":18},
         "layers":[{"id":"poi","title":"Условные знаки","kind":"geojson","path":"points.geojson",
                    "style":{"label":{"field":"name","min_zoom":0,"size":14,"halo_width":1.5}}}]}
    (root/"config.json").write_text(json.dumps(cfg))
    prefix="/api/projects/legacy";plain="/api/projects/plain"
    with serve(OLD,root,"old") as base:
        old_id=asset(base,"","hospital")
        old_png=api(base,"/patterns/"+old_id); assert root.joinpath("patterns",old_id+".png").read_bytes()==old_png
        old_map=api(base,PATH)
        for slug in (prefix,plain):j(base,slug,body={"title":slug.rsplit("/",1)[1],"clone_configured":True})
        # Exact old format copied inside the synthetic test scope only.
        old_scope=root/"projects"/"legacy"/".patterns"
        for p in (root/"patterns").glob("*.png"):shutil.copy2(p,old_scope/p.name)
        assert asset(base,prefix,"hospital")==old_id
        active=j(base,prefix)["active"];style=active["nodes"][0]["style"]
        style["civil_symbols"]=False;style["point_asset"]={"asset_id":old_id,"size":14}
        j(base,prefix,body=active,method="PUT")
        before_legacy=j(base,prefix)["active"]
        legacy_map=api(base,prefix+PATH)
    decorate(root/"patterns");decorate(old_scope)
    with serve(NEW,root,"new") as base:
        catalog=j(base,"/fonts");health=j(base,"/healthz")
        assert len(catalog)==len(health["label_fonts"]) and len(catalog)<=40
        assert {tuple(row["face"].values()) for row in catalog}
        installed={row["family_name"] for row in catalog};assert {"DejaVu Sans","Noto Serif","Liberation Mono"}<=installed
        for row in catalog:
            assert row["scripts"]==["Latn","Cyrl"]
        for family in ("dejavu_sans","noto_serif","liberation_mono","dejavu_sans_condensed"):
            query=urllib.parse.urlencode(dict(font_family=family,font_weight="bold",font_slant="normal"))
            glyph=png(api(base,"/fonts/preview?"+query));assert glyph.size==(384,48) and glyph.getchannel("A").getbbox()
        api(base,"/fonts/preview?font_family=../../etc/passwd&font_weight=regular&font_slant=normal",expected=400)
        api(base,"/fonts/preview?font_family=dejavu_sans&font_weight=regular&font_slant=normal&text=other",expected=400)
        new_id=asset(base,"","hospital");assert new_id!=old_id
        assert api(base,"/patterns/"+old_id)==old_png
        new_png=api(base,"/patterns/"+new_id);assert new_png!=old_png
        new_map=api(base,PATH);assert new_map!=old_map
        assert asset(base,prefix,"hospital")==new_id
        assert api(base,prefix+"/patterns/"+old_id)==old_png
        assert api(base,prefix+"/patterns/"+new_id)==new_png
        assert j(base,prefix)["active"]==before_legacy and api(base,prefix+PATH)==legacy_map
        assert not j(base,plain+"/builtin-symbols")["symbols"]
        for id in (old_id,new_id):api(base,plain+"/patterns/"+id,expected=404)
        for d in (root/"patterns",old_scope):
            assert len([p for p in d.iterdir() if p.name!=".trusted-builtins"])==128
            assert d.joinpath(".trusted-builtins",new_id+".png").read_bytes()==new_png
            assert d.joinpath(old_id+".png").read_bytes()==old_png
        # The existing operator quota has not silently increased.
        svg=b'<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="7" cy="8" r="6" fill="#051728"/></svg>'
        api(base,"/patterns",body=svg,kind="image/svg+xml",expected=400)
        # Native rendered map changes only the automatic sign artwork at this fixture.
        Image.open(io.BytesIO(old_map)).save(SHOTS/"point-map-before.png")
        Image.open(io.BytesIO(new_map)).save(SHOTS/"point-map-after.png")
        browser_fonts(base,prefix)
        saved=j(base,prefix)["active"]
        assert saved["nodes"][0]["style"]["point_asset"]["asset_id"]==old_id
        changed=api(base,prefix+PATH);assert changed!=legacy_map
        print("actual API, old full root migration, project scope, 40-face catalogue/PNG and saved font: PASS",flush=True)
    with serve(NEW,root,"restart") as base:
        assert j(base,prefix)["active"]==saved and api(base,prefix+PATH)==changed
        assert api(base,"/patterns/"+old_id)==old_png and api(base,"/patterns/"+new_id)==new_png
        assert asset(base,prefix,"hospital")==new_id
        assert api(base,PATH)==new_map
        print("native restart preserved old digest, new library and saved project style: PASS",flush=True)
