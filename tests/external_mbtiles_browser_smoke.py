"""Actual built React Data source registration for mounted, read-only MBTiles.
Usage: python tests/external_mbtiles_browser_smoke.py <bin> <web/dist> <evidence-dir>
Requires Pillow, Playwright and installed Chromium/Chrome. No mocked HTTP.
"""
import os, pathlib, tempfile,sys,json,shutil,io
from PIL import Image
from playwright.sync_api import sync_playwright
from vector_mbtiles_http_smoke import make_archive,make_normalized,Z,X,Y
from mounted_raster_mbtiles_http_smoke import archive
from metatile_http_smoke import Native
binary,dist,root=map(lambda x:pathlib.Path(x).resolve(),sys.argv[1:]);root.mkdir(parents=True,exist_ok=True)
chrome=os.getenv('CHROME_PATH') or shutil.which('google-chrome') or shutil.which('chromium');assert chrome,'installed Chrome required'
with tempfile.TemporaryDirectory() as tmp:
 work=pathlib.Path(tmp);d=work/'external';d.mkdir()
 make_archive(work/'fixture.mbtiles');make_normalized(d/'ready.mbtiles',work/'fixture.mbtiles');archive(d/'raster-ready.mbtiles','PNG',512,True,'tms')
 (work/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[],'view':{'lon':-45,'lat':40,'zoom':2}}))
 s=Native(binary,work,root/'external-browser-server.log',work/'projects',extra_env={'MAP_EXTERNAL_MBTILES_DIR':str(d),'MAP_WEB_DIST':str(dist),'MAP_PROJECT_EDITABLE_SOURCE_ZOOM':'1','MAP_MVT_ENABLE':'1'})
 try:
  prefix='/api/projects/ui';s.json(prefix,{'title':'External archive','clone_configured':False},'POST')
  layer=next(l for l in s.json('/layers') if l.get('vector_tile_layer')=='selected')
  with sync_playwright() as pw:
   browser=pw.chromium.launch(executable_path=chrome,args=['--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader'])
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
   # Use the same persisted archive source, now with opaque basic styling.
   # Compare actual rendered PNG and MapLibre viewport pixel coverage, no
   # simulated screenshots and no raw archive attribute passthrough.
   saved['view']={'lon':-70,'lat':57,'zoom':2}
   saved['nodes'][0]['style']={**saved['nodes'][0]['style'],'generalize':False,'fill':[0,1,0,1],'stroke':[0,0,0,0],'width':0,'point':[0,0,0,0],'radius':0}
   saved['nodes'][0]['filter']={'op':'eq','column':'kind','value':'keep'}
   s.json(prefix,saved,'PUT')
   node=saved['nodes'][0]['id'];assert s.json(prefix+'/layers')[0]['aggregate_mvt_eligible']
   for width,height in [(1440,900),(390,844)]:
    pg=browser.new_page(viewport={'width':width,'height':height})
    pg.add_init_script("localStorage.setItem('map-tile-gpu.language','ru')")
    reqs=[];responses=[];pg.on('request',lambda r:reqs.append(r.url));pg.on('response',lambda r:responses.append(r))
    pg.goto(s.base+'/studio?project=ui&lang=ru')
    pg.wait_for_function("document.querySelector('#tileStatus')?.innerText.match(/^PNG · [1-9]/)",timeout=120000)
    native=pg.locator('#map').screenshot(timeout=120000)
    start=len(reqs);pg.get_by_role('button',name='PBF + JSON',exact=True).click()
    pg.wait_for_function("document.querySelector('[data-vector-state=ready]')!==null",timeout=120000)
    vector=pg.locator('.maplibre-host').screenshot(timeout=120000)
    def green(data):
     im=Image.open(io.BytesIO(data)).convert('RGB');return im.size,{i for i,(r,g,b) in enumerate(im.getdata()) if r<25 and g>235 and b<25}
    a,old=green(native);b,new=green(vector)
    assert a==b and len(old)>100 and len(new)>100,(a,b,len(old),len(new))
    iou=len(old&new)/len(old|new);assert iou>=.90,(width,iou)
    actual=[r for r in responses if '/mvt-composite/2/1/1.pbf' in r.url and r.status==200]
    assert actual and any(('l_'+node.encode().hex()).encode() in r.body() for r in actual)
    assert all(b'never expose secret' not in r.body() and b'secret' not in r.body() for r in actual)
    assert any('/mvt-composite/' in url for url in reqs[start:]) and not any('/composite/' in url or '/tiles/' in url for url in reqs[start:] if '/mvt-composite/' not in url)
    (root/f'external-mbtiles-{width}-native.png').write_bytes(native);(root/f'external-mbtiles-{width}-maplibre.png').write_bytes(vector)
    print('EXTERNAL_MBTILES_REAL_MAPLIBRE_ALIGNMENT',width,len(old),len(new),round(iou,4),flush=True)
    pg.close()
   raster=next(l for l in s.json('/layers') if l.get('raster_tile_native_size')==512)
   rp='/api/projects/raster-ui';s.json(rp,{'title':'Ready raster','clone_configured':False},'POST')
   pg=browser.new_page(viewport={'width':1440,'height':900})
   pg.add_init_script("localStorage.setItem('map-tile-gpu.language','ru')")
   pg.goto(s.base+'/studio?project=raster-ui&workspace=data');pg.get_by_label('Разрешённый источник').wait_for(timeout=15000);pg.get_by_label('Разрешённый источник').select_option(value=raster['id'])
   info=pg.get_by_test_id('external-mbtiles-details');assert 'PNG' in info.inner_text() and '512 px' in info.inner_text() and 'z2–2' in info.inner_text(),info.inner_text()
   pg.screenshot(path=str(root/'external-raster-mbtiles-desktop.png'))
   pg.get_by_label('Алиас источника').fill('ready-raster');pg.get_by_role('button',name='Добавить источник',exact=True).click();pg.get_by_role('button',name='Добавить на карту',exact=True).click()
   with pg.expect_response(lambda r:r.url==s.base+rp and r.request.method=='PUT',timeout=20000) as response:
    pg.get_by_role('button',name='Сохранить данные',exact=True).click()
   assert response.value.ok,response.value.text()
   rnode=s.json(rp)['active']['nodes'][0];assert rnode['visible'] and rnode['min_zoom']==rnode['max_zoom']==2
   data=s.get(rp+f"/raster-mbtiles/{rnode['id']}/{Z}/{X}/{Y}.png")[0];assert Image.open(io.BytesIO(data)).size==(512,512)
   pg.set_viewport_size({'width':390,'height':844});pg.get_by_label('Разрешённый источник').select_option(value=raster['id']);pg.screenshot(path=str(root/'external-raster-mbtiles-mobile.png'))
   assert pg.evaluate('document.documentElement.scrollWidth<=innerWidth+1');pg.close()
   print('EXTERNAL_RASTER_MBTILES_ACTUAL_BROWSER_PASS source format/native size, explicit add/save, native512 PNG, desktop/mobile',flush=True)
   browser.close()
  print('EXTERNAL_MBTILES_ACTUAL_BROWSER_PASS desktop/mobile catalog source selection, explicit visible add, saved native PNG and actual MapLibre PBF alignment')
 finally:s.close()
