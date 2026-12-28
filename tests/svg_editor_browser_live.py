"""Exercise the actual SVG editor and scoped normalization API in a running local studio.

Usage: MAP_STUDIO_URL=http://127.0.0.1:8080 MAP_SYMBOL_EDITOR_SHOTS=/path python tests/svg_editor_browser_live.py
Uses an isolated local native renderer with the repository demo data; no network provider or remote site.
"""
import io
import json
import os
import re
import tempfile
from pathlib import Path
from urllib.parse import urlparse
from xml.etree import ElementTree as ET

from PIL import Image
from playwright.sync_api import sync_playwright

base = os.environ.get("MAP_STUDIO_URL", "http://127.0.0.1:8080").rstrip("/")
assert urlparse(base).hostname in ("127.0.0.1", "localhost"), "local native renderer only"
shots = Path(os.environ.get("MAP_SYMBOL_EDITOR_SHOTS", "svg-editor-shots"))
shots.mkdir(parents=True, exist_ok=True)


def drag(page, canvas, fr, to, touch):
    canvas.scroll_into_view_if_needed()
    box = canvas.bounding_box()
    assert box
    start = (box["x"] + box["width"] * fr[0], box["y"] + box["height"] * fr[1])
    end = (box["x"] + box["width"] * to[0], box["y"] + box["height"] * to[1])
    if not touch:
        page.mouse.move(*start)
        page.mouse.down()
        page.mouse.move(*end, steps=8)
        page.mouse.up()
    else:
        session = page.context.new_cdp_session(page)
        session.send("Input.dispatchTouchEvent", {"type": "touchStart", "touchPoints": [{"x": start[0], "y": start[1]}]})
        for i in range(1, 9):
            x = start[0] + (end[0] - start[0]) * i / 8
            y = start[1] + (end[1] - start[1]) * i / 8
            session.send("Input.dispatchTouchEvent", {"type": "touchMove", "touchPoints": [{"x": x, "y": y}]})
        session.send("Input.dispatchTouchEvent", {"type": "touchEnd", "touchPoints": []})
        session.detach()


def download(page, dialog, path):
    with page.expect_download() as result:
        dialog.get_by_role("button", name="Скачать SVG").click()
    result.value.save_as(path)
    return path.read_bytes()


with sync_playwright() as pw, tempfile.TemporaryDirectory() as work:
    browser = pw.chromium.launch(executable_path=os.environ.get("PATTERN_CHROMIUM", "/usr/bin/chromium"),
                                 args=["--no-sandbox", "--disable-dev-shm-usage"])
    for width, height in ((1440, 900), (390, 844)):
        mobile = width < 600
        context = browser.new_context(viewport={"width": width, "height": height}, has_touch=mobile, accept_downloads=True)
        page = context.new_page()
        page.set_default_timeout(25_000)
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        slug=f"svg-editor-{width}"
        prefix=f"/api/projects/{slug}"
        created=context.request.post(base+prefix,data={"title":slug,"clone_configured":True})
        assert created.ok, created.text()
        page.goto(base+f"/?project={slug}", wait_until="domcontentloaded")
        page.locator('#health[data-status="ok"]').wait_for()
        if mobile:
            page.get_by_role("button", name="Слои", exact=True).first.click()
        page.locator(".layer-name").filter(has_text="Лес и парки").first.click()
        page.get_by_role("button", name=re.compile("Создать.*загрузить узор|Заменить узор")).first.click()
        dialog = page.get_by_role("dialog", name="Редактор узора")
        canvas = dialog.get_by_label("Холст узора", exact=True)
        print("editor opened",width,flush=True)
        layers = dialog.locator(".svg-layer-list button")
        dialog.get_by_role("button", name="Очистить", exact=True).click()
        drag(page, canvas, (.12,.12), (.36,.36), mobile)
        assert layers.count() == 1
        dialog.locator(".svg-editor-toolbar select").select_option("rect")
        drag(page, canvas, (.45,.45), (.70,.69), mobile)
        assert layers.count() == 2, "second drawable layer"
        print("two shapes",width,flush=True)
        layers.first.click()
        dialog.get_by_label("Заливка", exact=True).check()
        dialog.get_by_label("Цвет заливки SVG").fill("#dfa030")
        x_before = float(dialog.get_by_label("Центр X", exact=True).input_value())
        drag(page, canvas, (.575,.57), (.65,.61), mobile)
        x_after = float(dialog.get_by_label("Центр X", exact=True).input_value())
        assert x_after > x_before + 2, "pointer drag moves selected shape"
        width_before = float(dialog.get_by_label("Ширина", exact=True).input_value())
        dialog.get_by_label("Ширина", exact=True).fill(str(width_before + 4))
        assert float(dialog.get_by_label("Ширина", exact=True).input_value()) > width_before
        dialog.get_by_label("Поворот, °", exact=True).fill("45")
        dialog.get_by_role("button", name="Повернуть на 90 градусов").click()
        assert float(dialog.get_by_label("Поворот, °", exact=True).input_value()) == 135
        print("transforms",width,flush=True)
        dialog.get_by_role("button", name="Опустить фигуру").click()
        assert "Эллипс" in layers.first.inner_text()
        dialog.get_by_role("button", name="Поднять фигуру").click()
        assert "Прямоугольник" in layers.first.inner_text()
        dialog.get_by_role("button", name="Дублировать фигуру").click()
        assert layers.count() == 3
        dialog.get_by_role("button", name="Удалить фигуру").click()
        assert layers.count() == 2
        dialog.get_by_role("button", name="Отменить", exact=True).click()
        assert layers.count() == 3
        dialog.get_by_role("button", name="Повторить", exact=True).click()
        assert layers.count() == 2
        dialog.locator(".svg-view-controls select").select_option("1.5")
        dialog.locator(".svg-view-controls select").select_option("1")
        dialog.get_by_label("Привязка", exact=True).check()
        page.screenshot(path=str(shots / f"svg-editor-{width}.png"))
        file = Path(work) / f"editable-{width}.svg"
        original = download(page, dialog, file)
        xml = ET.fromstring(original)
        assert len(xml) == 2 and b"rotate(135 " in original and b"#dfa030" in original
        # The typed subset is re-parsed, not inserted as markup.
        dialog.get_by_role("button", name="Очистить", exact=True).click()
        dialog.get_by_label("Редактируемый SVG", exact=True).set_input_files(file)
        dialog.get_by_text("Редактируемый SVG открыт. Можно отменить импорт.").wait_for()
        assert layers.count() == 2
        second = download(page, dialog, Path(work) / f"roundtrip-{width}.svg")
        assert original == second
        print("editable round-trip",width,flush=True)
        malicious = b'<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64"><script>window.__unexpected=1</script></svg>'
        dialog.get_by_label("Редактируемый SVG", exact=True).set_input_files({"name":"malicious.svg","mimeType":"image/svg+xml","buffer":malicious})
        dialog.get_by_text("SVG не входит в редактируемый набор.", exact=False).wait_for()
        assert layers.count() == 2 and not page.evaluate("window.__unexpected")
        assert original == download(page, dialog, Path(work) / f"unchanged-{width}.svg")
        # Insert a real editable star and reflect it without losing previous history.
        dialog.get_by_label("Готовая фигура").select_option("star")
        dialog.get_by_role("button", name="Добавить фигуру").click()
        assert layers.count() == 3
        dialog.get_by_role("button", name="Отразить горизонтально").click()
        assert b"<path" in download(page, dialog, Path(work) / f"star-{width}.svg")
        # Accepted common flat icon viewport imports normalized numeric shapes.
        flat = b'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8" fill="#abc"/><path d="M4 12 Q12 1 20 12 C18 20 6 20 4 12 Z" fill="#123456"/></svg>'
        dialog.get_by_label("Редактируемый SVG", exact=True).set_input_files({"name":"flat.svg","mimeType":"image/svg+xml","buffer":flat})
        dialog.get_by_text("SVG приведён к холсту; кривые преобразованы в точки. Можно отменить импорт.").wait_for()
        assert layers.count() == 2
        normalized = download(page, dialog, Path(work) / f"flat-{width}.svg")
        assert b'viewBox="0 0 64 64"' in normalized and b'#aabbcc' in normalized and b'<path' in normalized
        # Restore canonical fixture before native server normalization.
        dialog.get_by_label("Редактируемый SVG", exact=True).set_input_files(file)
        dialog.get_by_text("Редактируемый SVG открыт. Можно отменить импорт.").wait_for()
        assert original == download(page, dialog, Path(work) / f"restored-{width}.svg")
        with page.expect_response(lambda r:r.url.endswith(prefix+"/patterns") and r.request.method=="POST" and r.status==200) as response:
            dialog.get_by_role("button", name="Проверить и сохранить").click()
        asset = response.value.json()
        assert re.fullmatch("[0-9a-f]{64}", asset["asset_id"])
        checked = dialog.get_by_alt_text("Проверенный узор")
        checked.wait_for()
        page.wait_for_function("document.querySelector('img[alt=\"Проверенный узор\"]').naturalWidth>0")
        src = checked.get_attribute("src")
        assert src.startswith(prefix+"/patterns/")
        png = context.request.get(base + src).body()
        assert context.request.get(base+"/patterns/"+asset["asset_id"]).status==404
        assert Image.open(io.BytesIO(png)).size == (256,256)
        page.screenshot(path=str(shots / f"svg-editor-normalized-{width}.png"))
        assert page.evaluate("document.documentElement.scrollWidth===innerWidth")
        print("layout",width,dialog.evaluate('e=>({scroll:e.scrollWidth,client:e.clientWidth,over:[...e.querySelectorAll("*")].map(n=>({tag:n.tagName,cls:n.className?.baseVal??n.className,x:n.getBoundingClientRect().right-e.getBoundingClientRect().right,txt:(n.textContent??"").slice(0,40)})).filter(n=>n.x>1).sort((a,b)=>b.x-a.x).slice(0,8)})'),flush=True)
        assert dialog.evaluate("e=>e.scrollWidth<=e.clientWidth+1"), "modal must not overflow horizontally"
        dialog.get_by_role("button", name="Выбрать узор").click()
        page.get_by_role("button",name="Применить",exact=True).click()
        if not mobile:
            page.get_by_role("button",name="Сохранить настройки проекта",exact=True).click()
            page.get_by_text("Настройки сохранены в проекте.",exact=False).wait_for()
            active=context.request.get(base+prefix).json()["active"]
            forest=next(n for n in active["nodes"] if n.get("id")=="forest")
            assert forest["style"]["pattern"]["asset_id"]==asset["asset_id"]
        assert not errors, errors
        print("actual SVG editor", width, "PASS (touch)" if mobile else "PASS (mouse)")
        context.close()
    browser.close()
