"""Actual built React Data source registration for mounted, read-only MBTiles.
Usage: python tests/external_mbtiles_browser_smoke.py <bin> <web/dist> <evidence-dir>
Requires Pillow, Playwright and installed Chromium/Chrome. No mocked HTTP.
"""
import os, pathlib, tempfile,sys,json,shutil
from playwright.sync_api import sync_playwright
from vector_mbtiles_http_smoke import make_archive,make_normalized,Z,X,Y
from metatile_http_smoke import Native
binary,dist,root=map(lambda x:pathlib.Path(x).resolve(),sys.argv[1:]);root.mkdir(parents=True,exist_ok=True)
chrome=os.getenv('CHROME_PATH') or shutil.which('google-chrome') or shutil.which('chromium');assert chrome,'installed Chrome required'
with tempfile.TemporaryDirectory() as tmp:
 work=pathlib.Path(tmp);d=work/'external';d.mkdir()
 make_archive(work/'fixture.mbtiles');make_normalized(d/'ready.mbtiles',work/'fixture.mbtiles')
 (work/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[],'view':{'lon':-45,'lat':40,'zoom':2}}))
 s=Native(binary,work,root/'external-browser-server.log',work/'projects',extra_env={'MAP_EXTERNAL_MBTILES_DIR':str(d),'MAP_WEB_DIST':str(dist),'MAP_PROJECT_EDITABLE_SOURCE_ZOOM':'1'})
 try:
  prefix='/api/projects/ui';s.json(prefix,{'title':'External archive','clone_configured':False},'POST')
  layer=next(l for l in s.json('/layers') if l['vector_tile_layer']=='selected')
  with sync_playwright() as pw:
   browser=pw.chromium.launch(executable_path=chrome,args=['--no-sandbox','--disable-dev-shm-usage'])
   page=browser.new_page(viewport={'width':1440,'height':900})
   page.add_init_script("localStorage.setItem('map-tile-gpu.language','ru')")
   page.goto(s.base+'/studio?project=ui&workspace=data');page.wait_for_load_state('networkidle')
   select=page.get_by_label('Разрешённый источник');select.wait_for(timeout=15000);select.select_option(value=layer['id'])
   info=page.get_by_test_id('external-mbtiles-details');assert 'z2–2' in info.inner_text() and '3' in info.inner_text(),info.inner_text()
   page.screenshot(path=str(root/'external-mbtiles-desktop.png'),full_page=False)
   page.get_by_label('Алиас источника').fill('ready')
   page.get_by_role('button',name='Добавить источник',exact=True).click()
   page.get_by_role('button',name='Добавить на карту',exact=True).click()
   with page.expect_response(lambda r:r.url==s.base+prefix and r.request.method=='PUT',timeout=20000) as response:
    page.get_by_role('button',name='Сохранить данные',exact=True).click()
   assert response.value.ok,response.value.text()
   page.wait_for_function("document.querySelector('.data-draft-actions button.primary')?.disabled",timeout=20000)
   saved=s.json(prefix)['active'];assert len(saved['sources'])==1 and len(saved['nodes'])==1 and saved['nodes'][0]['visible'],saved
   assert saved['nodes'][0]['min_zoom']==2 and saved['nodes'][0]['max_zoom']==2
   data=s.get(prefix+f"/tiles/{saved['nodes'][0]['id']}/{Z}/{X}/{Y}.png")[0];assert data.startswith(b'\x89PNG')
   page.set_viewport_size({'width':390,'height':844});page.wait_for_timeout(500);select.select_option(value=layer['id'])
   page.screenshot(path=str(root/'external-mbtiles-mobile.png'),full_page=False)
   assert page.evaluate('document.documentElement.scrollWidth<=innerWidth+1')
   browser.close()
  print('EXTERNAL_MBTILES_ACTUAL_BROWSER_PASS desktop/mobile catalog source selection, explicit visible add, save and native PNG')
 finally:s.close()
