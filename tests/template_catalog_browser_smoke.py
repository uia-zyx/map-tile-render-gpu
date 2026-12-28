"""Production browser interaction with isolated synthetic project metadata.
No claim of native rendering; native project and SVG fixtures cover persistence.
Usage: CHROME_PATH=... python tests/template_catalog_browser_smoke.py [shots]
"""
import os,sys,threading,http.server
from pathlib import Path
from playwright.sync_api import sync_playwright
from react_update_depth_mock import H
out=Path(sys.argv[1] if len(sys.argv)>1 else 'template-shots')
out.mkdir(parents=True,exist_ok=True)
with http.server.ThreadingHTTPServer(('127.0.0.1',0),H) as server:
 worker=threading.Thread(target=server.serve_forever,daemon=True);worker.start()
 try:
  with sync_playwright() as pw:
   browser=pw.chromium.launch(executable_path=os.environ.get('CHROME_PATH','/usr/bin/chromium'),args=['--no-sandbox','--disable-dev-shm-usage'])
   for width,height,lang in [(1440,900,'ru'),(390,844,'en')]:
    ctx=browser.new_context(viewport={'width':width,'height':height},has_touch=width<600,accept_downloads=True)
    page=ctx.new_page();page.set_default_timeout(12000);errors=[];page.on('pageerror',lambda e:errors.append(str(e)))
    page.goto(f'http://127.0.0.1:{server.server_port}/studio?project=react-fixture&lang={lang}',wait_until='domcontentloaded')
    page.locator('#health[data-status="ok"]').wait_for(state="attached")
    if width<600:page.get_by_role('button',name='Layers',exact=True).first.click()
    forest=page.locator('[data-node-id="forest"]')
    forest.locator('.tree-action').click()
    page.get_by_role('menuitem',name='Выбрать шаблон' if lang=='ru' else 'Choose template',exact=True).click()
    dialog=page.locator('dialog.style-template-modal[open]');dialog.wait_for()
    category=dialog.locator('.style-template-filter select');category.select_option('vegetation')
    assert dialog.locator('.style-template-card').count()>=5
    assert not dialog.locator('.style-template-card').filter(has_text='Major road').count()
    search=dialog.locator('.style-template-search input')
    search.fill('Лес' if lang=='en' else 'forest')
    assert dialog.locator('.style-template-card').count()==2
    search.fill('')
    assert dialog.evaluate('e=>e.scrollWidth<=e.clientWidth+1')
    page.screenshot(path=str(out/f'catalog-{width}.png'))
    chosen=dialog.locator('.style-template-card').filter(has_text='Лес · тёмная карта' if lang=='ru' else 'Forest · dark map')
    chosen.locator('button.primary').click();dialog.wait_for(state='detached')
    page.locator('.style-editor .tag.pending').wait_for()
    page.locator('.style-history-buttons button').first.click()
    page.locator('.style-editor .tag.pending').wait_for(state='detached')
    page.locator('.style-history-buttons button').last.click()
    page.locator('.style-editor .tag.pending').wait_for()
    page.locator('.style-editor .pattern-options button.secondary').first.click()
    svg=page.locator('dialog.svg-editor-modal');svg.wait_for()
    svg.locator('.svg-preset-row select').select_option('star')
    svg.locator('.svg-preset-row button').click()
    assert svg.locator('.svg-layer-list button').count()==2
    svg.get_by_role('button',name='Отразить горизонтально' if lang=='ru' else 'Flip horizontally').click()
    flat=b'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8" fill="#abc"/><path d="M4 12 Q12 1 20 12 C18 20 6 20 4 12 Z" fill="#123456"/></svg>'
    field=svg.locator('input[type=file]')
    field.set_input_files({'name':'flat.svg','mimeType':'image/svg+xml','buffer':flat})
    state=svg.locator('.svg-layer-list button');assert state.count()==2
    with page.expect_download() as downloaded:svg.locator('.svg-doc-actions button').last.click()
    content=Path(downloaded.value.path()).read_bytes()
    assert b'#aabbcc' in content and b'<path' in content and b'viewBox="0 0 64 64"' in content,content
    evil=b'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8" fill="url(https://example.invalid/x)"/></svg>'
    field.set_input_files({'name':'bad.svg','mimeType':'image/svg+xml','buffer':evil})
    assert svg.locator('.svg-layer-list button').count()==2
    with page.expect_download() as downloaded:svg.locator('.svg-doc-actions button').last.click()
    assert Path(downloaded.value.path()).read_bytes()==content
    assert svg.evaluate('e=>e.scrollWidth<=e.clientWidth+1')
    page.screenshot(path=str(out/f'svg-{width}.png'))
    assert not errors,errors
    print(f'CATALOG SVG BROWSER PASS {width} {lang}: context/category/RU+EN search, geometry, undo/redo, preset/mirror, flat icon safe import and rejection, no overflow',flush=True)
    ctx.close()
   browser.close()
 finally:server.shutdown();worker.join(timeout=3)
