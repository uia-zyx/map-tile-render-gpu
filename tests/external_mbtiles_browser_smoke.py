"""Actual built React Data source registration for mounted, read-only MBTiles.
Usage: python tests/external_mbtiles_browser_smoke.py <bin> <web/dist> <evidence-dir>
Requires Pillow, Playwright and installed Chromium/Chrome. No mocked HTTP.
"""
import os, pathlib, tempfile,sys,json,shutil,io,gzip,sqlite3
from PIL import Image
from playwright.sync_api import sync_playwright
from vector_mbtiles_http_smoke import make_archive,make_normalized,fixture_blob,Z,X,Y
from mounted_raster_mbtiles_http_smoke import archive
from metatile_http_smoke import Native
binary,dist,root=map(lambda x:pathlib.Path(x).resolve(),sys.argv[1:]);root.mkdir(parents=True,exist_ok=True)
chrome=os.getenv('CHROME_PATH') or shutil.which('google-chrome') or shutil.which('chromium');assert chrome,'installed Chrome required'
with tempfile.TemporaryDirectory() as tmp:
 work=pathlib.Path(tmp);d=work/'external';d.mkdir()
 # The reusable native negative fixture deliberately contains a corrupt
 # z2/x2/y1 PBF. A real broad browser viewport requests that neighbor, so
 # build a *ready*, valid browser archive without weakening the native
 # corruption regression. Keep distinct gzip bytes/content IDs.
 make_archive(work/'fixture.mbtiles')
 with sqlite3.connect(work/'fixture.mbtiles') as db:
  db.execute('UPDATE tiles SET tile_data=? WHERE zoom_level=2 AND tile_column=2 AND tile_row=2',(gzip.compress(fixture_blob(),mtime=12345),))
 make_normalized(d/'ready.mbtiles',work/'fixture.mbtiles')
 archive(d/'raster-ready.mbtiles','PNG',512,True,'tms')
 # Likewise native raster fixture has a mismatched-size negative tile.
 # This browser archive is valid; retain a real indexed neighboring image.
 with sqlite3.connect(d/'raster-ready.mbtiles') as db:
  db.execute('UPDATE map SET tile_id=(SELECT tile_id FROM map WHERE zoom_level=2 AND tile_column=1 AND tile_row=2) WHERE zoom_level=2 AND tile_column=2 AND tile_row=1')
  db.execute('DELETE FROM images WHERE tile_id NOT IN (SELECT tile_id FROM map)')
 (work/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[],'view':{'lon':-45,'lat':40,'zoom':2}}))
 s=Native(binary,work,root/'external-browser-server.log',work/'projects',extra_env={'MAP_EXTERNAL_MBTILES_DIR':str(d),'MAP_WEB_DIST':str(dist),'MAP_PROJECT_EDITABLE_SOURCE_ZOOM':'1','MAP_MVT_ENABLE':'1'})
 try:
  prefix='/api/projects/ui';s.json(prefix,{'title':'External archive','clone_configured':False},'POST')
  layer=next(l for l in s.json('/layers') if l.get('vector_tile_layer')=='selected')
  with sync_playwright() as pw:
   browser=pw.chromium.launch(executable_path=chrome,args=['--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader'])
   page=browser.new_page(viewport={'width':1440,'height':900})
   page.add_init_script("localStorage.setItem('map-tile-gpu.language','ru')")
   page.goto(s.base+'/studio?project=ui&workspace=data');page.wait_for_load_state('networkidle');page.locator('.data-advanced-workflow>summary').click()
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
   # Use the same persisted archive source, now with opaque basic styling.
   # Compare actual rendered PNG and MapLibre viewport pixel coverage, no
   # simulated screenshots and no raw archive attribute passthrough.
   saved['view']={'lon':-70,'lat':57,'zoom':2}
   saved['nodes'][0]['style']={**saved['nodes'][0]['style'],'generalize':False,'fill':[0,1,0,1],'stroke':[0,0,0,0],'width':0,'point':[0,0,0,0],'radius':0}
   saved['nodes'][0]['filter']={'op':'eq','column':'kind','value':'keep'}
   s.json(prefix,saved,'PUT')
   node=saved['nodes'][0]['id'];assert s.json(prefix+'/layers')[0]['aggregate_mvt_eligible']
   # This source is native z2: preflight the complete 4x4 world, not a
   # single chosen pixel, so every desktop/mobile viewport neighbor is
   # validated by the actual server before testing browser rendering.
   expected_layer=('l_'+node.encode().hex()).encode()
   for tx in range(1<<Z):
    for ty in range(1<<Z):
     code,_,body,_=s.call(prefix+f'/mvt-composite/{Z}/{tx}/{ty}.pbf?layers={node}')
     assert code==200 and expected_layer in body,(Z,tx,ty,code,body[:300])
   print('EXTERNAL_MBTILES_BROWSER_PREFLIGHT_PASS 16 native vector PBF tiles including valid neighbor',flush=True)
   for width,height in [(1440,900),(390,844)]:
    pg=browser.new_page(viewport={'width':width,'height':height})
    pg.add_init_script("localStorage.setItem('map-tile-gpu.language','ru')")
    reqs=[];responses=[];console=[];errors=[];failed=[]
    pg.on('request',lambda r:reqs.append(r.url));pg.on('response',lambda r:responses.append(r))
    pg.on('console',lambda m:console.append([m.type,m.text]));pg.on('pageerror',lambda e:errors.append(str(e)));pg.on('requestfailed',lambda r:failed.append([r.url,r.failure]))
    try:
     pg.goto(s.base+'/studio?project=ui&lang=ru')
     pg.wait_for_function("document.querySelector('#tileStatus')?.innerText.match(/^PNG · [1-9]/)",timeout=120000)
     native=pg.locator('#map').screenshot(timeout=120000)
     start=len(reqs);pg.get_by_role('button',name='PBF + JSON',exact=True).click()
     pg.wait_for_function("document.querySelector('[data-vector-state=ready],[data-vector-state=error]')!==null || !!document.querySelector('.maplibre-blocked button')",timeout=120000)
     assert pg.locator('[data-vector-state=ready]').count()==1,'external vector mode never reached ready'
     vector=pg.locator('.maplibre-host').screenshot(timeout=120000)
    except Exception:
     state=pg.evaluate("()=>({state:document.querySelector('[data-vector-state]')?.outerHTML,blocked:document.querySelector('.maplibre-blocked')?.outerHTML,mode:document.querySelector('.map-output-switch')?.outerHTML,resources:performance.getEntriesByType('resource').filter(r=>r.name.includes('mvt-composite')).map(r=>({name:r.name,status:r.responseStatus}))})")
     evidence={'width':width,'state':state,'requests':reqs[-100:],'responses':[(r.status,r.url) for r in responses[-100:]],'console':console[-100:],'errors':errors,'failed':failed,'server':(root/'external-browser-server.log').read_text()[-24000:]}
     (root/f'external-mbtiles-{width}-diagnostic.json').write_text(json.dumps(evidence,ensure_ascii=False,indent=2));print('EXTERNAL_MBTILES_BROWSER_FAILURE',json.dumps(evidence,ensure_ascii=False),flush=True)
     try:pg.screenshot(path=str(root/f'external-mbtiles-{width}-diagnostic.png'),timeout=30000)
     except Exception as capture:print('DIAGNOSTIC_CAPTURE_FAILURE',str(capture),flush=True)
     raise
    def green(data):
     im=Image.open(io.BytesIO(data)).convert('RGB');return im.size,{i for i,(r,g,b) in enumerate(im.getdata()) if r<25 and g>235 and b<25}
    a,old=green(native);b,new=green(vector)
    assert a==b and len(old)>100 and len(new)>100,(a,b,len(old),len(new))
    iou=len(old&new)/len(old|new);assert iou>=.90,(width,iou)
    actual=[r for r in responses if '/mvt-composite/2/1/1.pbf' in r.url and r.status==200]
    assert actual and any(('l_'+node.encode().hex()).encode() in r.body() for r in actual)
    assert all(b'never expose secret' not in r.body() and b'secret' not in r.body() for r in actual)
    assert any('/mvt-composite/' in url for url in reqs[start:]) and not any('/composite/' in url or '/tiles/' in url for url in reqs[start:] if '/mvt-composite/' not in url)
    assert all(r.status==200 for r in responses if '/mvt-composite/' in r.url),[(r.status,r.url) for r in responses if '/mvt-composite/' in r.url]
    (root/f'external-mbtiles-{width}-native.png').write_bytes(native);(root/f'external-mbtiles-{width}-maplibre.png').write_bytes(vector)
    print('EXTERNAL_MBTILES_REAL_MAPLIBRE_ALIGNMENT',width,len(old),len(new),round(iou,4),flush=True)
    pg.close()
   raster=next(l for l in s.json('/layers') if l.get('raster_tile_native_size')==512)
   rp='/api/projects/raster-ui';s.json(rp,{'title':'Ready raster','clone_configured':False},'POST')
   pg=browser.new_page(viewport={'width':1440,'height':900})
   pg.add_init_script("localStorage.setItem('map-tile-gpu.language','ru')")
   pg.goto(s.base+'/studio?project=raster-ui&workspace=data');pg.locator('.data-advanced-workflow>summary').click();pg.get_by_label('Разрешённый источник').wait_for(timeout=15000);pg.get_by_label('Разрешённый источник').select_option(value=raster['id'])
   info=pg.get_by_test_id('external-mbtiles-details');assert 'PNG' in info.inner_text() and '512 px' in info.inner_text() and 'z2–2' in info.inner_text(),info.inner_text()
   pg.screenshot(path=str(root/'external-raster-mbtiles-desktop.png'))
   pg.get_by_label('Алиас источника').fill('ready-raster');pg.get_by_role('button',name='Добавить источник',exact=True).click();pg.get_by_role('button',name='Добавить на карту',exact=True).click()
   with pg.expect_response(lambda r:r.url==s.base+rp and r.request.method=='PUT',timeout=20000) as response:
    pg.get_by_role('button',name='Сохранить данные',exact=True).click()
   assert response.value.ok,response.value.text()
   rnode=s.json(rp)['active']['nodes'][0];assert rnode['visible'] and rnode['min_zoom']==rnode['max_zoom']==2
   data=s.get(rp+f"/raster-mbtiles/{rnode['id']}/{Z}/{X}/{Y}.png")[0];assert Image.open(io.BytesIO(data)).size==(512,512)
   for tx in range(1<<Z):
    for ty in range(1<<Z):
     data=s.get(rp+f"/composite/{Z}/{tx}/{ty}.png?layers={rnode['id']}&renderer=cpu")[0];assert Image.open(io.BytesIO(data)).size==(256,256)
   print('EXTERNAL_RASTER_MBTILES_BROWSER_PREFLIGHT_PASS 16 native composite tiles including valid neighbor',flush=True)
   pg.set_viewport_size({'width':390,'height':844});pg.get_by_label('Разрешённый источник').select_option(value=raster['id']);pg.screenshot(path=str(root/'external-raster-mbtiles-mobile.png'))
   assert pg.evaluate('document.documentElement.scrollWidth<=innerWidth+1');pg.close()
   print('EXTERNAL_RASTER_MBTILES_ACTUAL_BROWSER_PASS source format/native size, explicit add/save, native512 PNG, desktop/mobile',flush=True)
   browser.close()
  print('EXTERNAL_MBTILES_ACTUAL_BROWSER_PASS desktop/mobile catalog source selection, explicit visible add, saved native PNG and actual MapLibre PBF alignment')
 finally:s.close()
