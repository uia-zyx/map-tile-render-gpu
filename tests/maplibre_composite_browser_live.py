"""Actual Rust aggregate MVT + MapLibre GL browser; no fetch mocks.
Usage: python tests/maplibre_composite_browser_live.py <bin> <web/dist> <evidence-dir>
Requires Chromium, Playwright and Pillow. SwiftShader is a software WebGL gate,
not a physical GPU performance measurement.
"""
import contextlib, io, json, math, os, pathlib, socket, subprocess, sys, tempfile, time, shutil
from urllib.request import Request, urlopen
from urllib.parse import urlparse, parse_qs
from PIL import Image
from playwright.sync_api import sync_playwright
BIN,DIST,OUT=map(lambda x:pathlib.Path(x).resolve(),sys.argv[1:]);OUT.mkdir(parents=True,exist_ok=True)
z,x,y=2,1,1

def coord(a,b):
 n=2**z
 return [(x+a/256)/n*360-180,math.degrees(math.atan(math.sinh(math.pi*(1-2*(y+b/256)/n))))]
def polygon(points):return {'type':'FeatureCollection','features':[{'type':'Feature','properties':{'private':'NEVER_AGGREGATE_ATTRIBUTE'},'geometry':{'type':'Polygon','coordinates':[[coord(a,b) for a,b in points]]}}]}
def put(path,value):path.write_text(json.dumps(value))
def prepare(root):
 put(root/'left.geojson',polygon([(58,80),(120,80),(120,172),(58,172),(58,80)]));put(root/'right.geojson',polygon([(136,80),(198,80),(198,172),(136,172),(136,80)]))
 base={'kind':'geojson','min_zoom':0,'max_zoom':22}
 style=lambda color:{'generalize':False,'fill':color,'stroke':[0,0,0,0],'width':0,'point':[0,0,0,0],'radius':0}
 layers=[dict(base,id='left',title='Left magenta',path='left.geojson',style=style([1,0,1,1])),dict(base,id='right',title='Right cyan',path='right.geojson',style=style([0,1,1,1])),dict(base,id='advanced',title='Advanced label',path='left.geojson',visible=False,style={**style([1,0,0,1]),'label':{'field':'private'}})]
 lon,lat=coord(128,150);cfg={'renderer':'cpu','layers':layers,'view':{'lon':lon,'lat':lat,'zoom':z}}
 if os.environ.get('MAP_TILE_TEST_POSTGIS_DSN'):
  layers.append({'id':'real-road','title':'Indexed PostGIS road','kind':'postgis','style':{'generalize':False,'fill':[0,0,0,0],'point':[0,0,0,0],'radius':0,'stroke':[1,1,0,1],'width':5}})
  cfg['catalog']={'sources':[{'id':'fixture','title':'Actual PostGIS','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':'roads','schema':'map_tile_test','table':'aggregate_roads','geometry_column':'geom'}]}],'trees':[{'source_id':'fixture','table_id':'roads','nodes':[{'kind':'layer','layer_id':'real-road','filter':{'op':'eq','column':'active','value':True}}]}]}
 put(root/'config.json',cfg)
def http(base,path,value=None):
 with urlopen(Request(base+path,data=None if value is None else json.dumps(value).encode(),headers={'Content-Type':'application/json'}),timeout=30) as r:return r.read()
@contextlib.contextmanager
def server(root):
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') and 'OPENAI' not in k};env.update(MAP_CONFIG=str(root/'config.json'),MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_AI_ENABLE='0',MAP_MVT_ENABLE='1',MAP_PROJECTS_DIR=str(root/'projects'),MAP_WEB_DIST=str(DIST))
 if os.environ.get('MAP_TILE_TEST_POSTGIS_DSN'):env['MAP_TILE_TEST_POSTGIS_DSN']=os.environ['MAP_TILE_TEST_POSTGIS_DSN']
 with (root/'server.log').open('wb') as log:
  proc=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=log,stderr=log)
  try:
   for _ in range(150):
    assert proc.poll() is None,(root/'server.log').read_text()
    try: h=json.loads(http(base,'/healthz'));break
    except OSError:time.sleep(.15)
   else:raise AssertionError('startup timeout')
   assert h['style_features']['aggregate_vector_mvt'] is True,h
   http(base,'/api/projects/vector-live',{'title':'Vector live'})
   yield base
  finally:
   proc.terminate();proc.wait(timeout=20)
def colors(raw):
 im=Image.open(io.BytesIO(raw)).convert('RGB');px=list(im.getdata());return {'magenta':sum(r>235 and b>235 and g<25 for r,g,b in px),'cyan':sum(g>235 and b>235 and r<25 for r,g,b in px),'green':sum(g>235 and r<25 and b<25 for r,g,b in px),'yellow':sum(r>235 and g>235 and b<25 for r,g,b in px)}
def wait_png(page):page.wait_for_function("document.querySelector('#tileStatus')?.innerText.match(/^PNG · [1-9]/)",timeout=120000)
def wait_vector(page,reqs,responses,errors,console,failed,root,label):
 # Fail immediately on a visible explicit error/block (not a silent fallback),
 # and preserve real page/network/worker evidence even when ready never arrives.
 try:
  page.wait_for_function("""document.querySelector('[data-vector-state=ready],[data-vector-state=error]')!==null || !!document.querySelector('.maplibre-blocked button')""",timeout=120000)
  if page.locator('[data-vector-state=ready]').count()!=1:raise AssertionError('vector mode did not become ready')
 except Exception:
  state=page.evaluate("""()=>({state:document.querySelector('[data-vector-state]')?.outerHTML,blocked:document.querySelector('.maplibre-blocked')?.outerHTML,host:!!document.querySelector('.maplibre-host'),canvas:document.querySelector('.maplibre-host canvas')?.outerHTML,mode:document.querySelector('.map-output-switch')?.outerHTML,resources:performance.getEntriesByType('resource').filter(x=>/worker|mvt-composite|MapLibreCanvas/i.test(x.name)).map(x=>({name:x.name,status:x.responseStatus,duration:x.duration}))})""")
  evidence={'label':label,'state':state,'requests':reqs[-60:],'responses':[(r.status,r.url) for r in responses[-60:]],'page_errors':errors,'console':console[-70:],'failed_requests':failed[-30:],'server_log':(root/'server.log').read_text()[-16000:]}
  (OUT/(label+'-diagnostic.json')).write_text(json.dumps(evidence,ensure_ascii=False,indent=2));print('MAPLIBRE_REAL_FAILURE',json.dumps(evidence,ensure_ascii=False),flush=True)
  try:page.screenshot(path=str(OUT/(label+'-diagnostic.png')),timeout=30000)
  except Exception as capture_error:print('DIAGNOSTIC_CAPTURE_FAILURE',str(capture_error))
  raise
def snapshot(page,selector,name):
 # The CSS host must occupy the genuine viewport, not MapLibre's fallback
 # canvas inside a zero-height hidden container after its lazy CSS import.
 def metrics():
  return page.evaluate("""selector=>{const el=document.querySelector(selector);const r=el?.getBoundingClientRect();const p=el?.parentElement?.getBoundingClientRect();return {w:r?.width,h:r?.height,x:r?.x,y:r?.y,pw:p?.width,ph:p?.height,dpr:devicePixelRatio,state:document.querySelector('[data-vector-state]')?.getAttribute('data-vector-state'),position:el?getComputedStyle(el).position:null,canvasWidth:el?.querySelector('canvas')?.width,canvasHeight:el?.querySelector('canvas')?.height}}""",selector)
 page.locator(selector).wait_for(state='visible',timeout=120000)
 if selector=='.maplibre-host':
  page.wait_for_function("""()=>{const e=document.querySelector('.maplibre-host');const r=e?.getBoundingClientRect(),p=e?.parentElement?.getBoundingClientRect();return !!r&&!!p&&r.width>100&&r.height>100&&Math.abs(r.width-p.width)<2&&Math.abs(r.height-p.height)<2&&getComputedStyle(e).position==='absolute'&&document.querySelector('[data-vector-state=ready]')!==null}""",timeout=120000)
 before=metrics();raw=page.locator(selector).screenshot(timeout=120000,scale='device');after=metrics()
 assert before==after,{'before':before,'after':after}
 im=Image.open(io.BytesIO(raw));assert abs(im.width-before['w']*before['dpr'])<=2 and abs(im.height-before['h']*before['dpr'])<=2,(im.size,before)
 if selector=='.maplibre-host':
  assert before['state']=='ready' and abs(before['canvasWidth']-im.width)<=2 and abs(before['canvasHeight']-im.height)<=2,(before,im.size)
 print('LIVE_MAP_CAPTURE',name,before,im.size,flush=True)
 (OUT/(name+'.png')).write_bytes(raw);return colors(raw)
with tempfile.TemporaryDirectory() as d:
 root=pathlib.Path(d);prepare(root)
 with server(root) as base,sync_playwright() as pw:
  browser=pw.chromium.launch(executable_path=os.environ.get('MAP_BROWSER_EXECUTABLE') or shutil.which('google-chrome') or shutil.which('chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader'])
  for w,h,dpr in [(1440,900,1),(390,844,2)]:
   page=browser.new_page(viewport={'width':w,'height':h},device_scale_factor=dpr,accept_downloads=True,locale='ru-RU');reqs=[];responses=[];errors=[];console=[];failed=[]
   page.on('request',lambda r:reqs.append(r.url));page.on('response',lambda r:responses.append(r));page.on('pageerror',lambda e:errors.append(str(e)));page.on('console',lambda m:console.append([m.type,m.text]));page.on('requestfailed',lambda r:failed.append([r.url,r.failure]))
   page.goto(base+'/studio?project=vector-live&lang=ru');wait_png(page)
   old=snapshot(page,'#map',f'{w}-native-png');assert old['cyan']>100 and (old['magenta']>100 if w>600 else old['green']>100) and (not os.environ.get('MAP_TILE_TEST_POSTGIS_DSN') or old['yellow']>20),old
   before=len(reqs);page.get_by_role('button',name='PBF + JSON',exact=True).click();wait_vector(page,reqs,responses,errors,console,failed,root,str(w))
   new=snapshot(page,'.maplibre-host',f'{w}-maplibre');assert new['cyan']>100 and (new['magenta']>100 if w>600 else new['green']>100) and (not os.environ.get('MAP_TILE_TEST_POSTGIS_DSN') or new['yellow']>20),new
   vector=[u for u in reqs[before:] if '/mvt-composite/' in u];expected_ids='left,right'+(',real-road' if os.environ.get('MAP_TILE_TEST_POSTGIS_DSN') else '');assert vector and all(parse_qs(urlparse(u).query).get('layers')==[expected_ids] for u in vector),vector
   assert all(parse_qs(urlparse(u).query).get('rev') for u in vector),vector
   assert not any('/mvt/' in u or '/tiles/' in u or '/composite/' in u for u in reqs[before:] if '/mvt-composite/' not in u),reqs[before:]
   nonempty=[r for r in responses if '/mvt-composite/' in r.url and r.status==200 and len(r.body())>0];assert nonempty
   raw=next(r.body() for r in nonempty if b'l_6c656674' in r.body() and b'l_7269676874' in r.body());assert b'NEVER_AGGREGATE_ATTRIBUTE' not in raw;assert all(b'never expose' not in r.body() for r in nonempty)
   (OUT/f'{w}-actual.pbf').write_bytes(raw)
   with page.expect_download() as downloaded:page.get_by_role('button',name='Скачать стиль JSON').click()
   path=OUT/f'{w}-style.json';downloaded.value.save_as(path);spec=json.loads(path.read_text());assert len(spec['sources'])==1 and spec['sources']['map-data']['type']=='vector';expected_layers={'l_6c656674','l_7269676874'}|({'l_7265616c2d726f6164'} if os.environ.get('MAP_TILE_TEST_POSTGIS_DSN') else set());assert {l.get('source-layer') for l in spec['layers'] if l['type']!='background'}==expected_layers
   if w>600:
    # Select the actual layer name, not the preceding drag handle whose
    # accessible label also contains the title.
    try:
     page.locator('[data-node-id="left"] .layer-name').click(timeout=120000)
     page.locator('#studio-dock-right .selected-title h2').get_by_text('Left magenta',exact=True).wait_for(timeout=120000)
     fill=page.locator('#studio-dock-right').get_by_label('Заливка цвет',exact=True);fill.wait_for(timeout=120000);assert fill.input_value()=='#ff00ff';fill.fill('#00ff00',timeout=120000)
     before=len(reqs);page.get_by_role('button',name='Применить',exact=True).click(timeout=120000);wait_vector(page,reqs,responses,errors,console,failed,root,str(w))
    except Exception:
     details=page.evaluate("""()=>({selected:document.querySelector('.layer-row.selected')?.getAttribute('data-node-id'),inspector:document.querySelector('#studio-dock-right .selected-title')?.innerText,dock:document.querySelector('#studio-dock-right')?.innerText,colorLabels:[...document.querySelectorAll('#studio-dock-right input[type=color]')].map(e=>[e.getAttribute('aria-label'),e.value])})""")
     (OUT/'paint-control-failure.json').write_text(json.dumps(details,ensure_ascii=False,indent=2));print('MAPLIBRE_PAINT_CONTROL_FAILURE',json.dumps(details,ensure_ascii=False),flush=True)
     try:page.screenshot(path=str(OUT/'paint-control-failure.png'),timeout=120000)
     except Exception as capture_error:print('DIAGNOSTIC_CAPTURE_FAILURE',str(capture_error))
     raise
    changed=snapshot(page,'.maplibre-host','desktop-paint-preview');assert changed['green']>100 and changed['cyan']>100 and changed['magenta']==0,changed
    assert not any('/mvt-composite/' in u for u in reqs[before:]),'paint-only change must retain existing vector source'
    page.get_by_role('button',name='Сохранить настройки проекта',exact=True).click();page.wait_for_function("!document.querySelector('.pending')")
    page.screenshot(path=str(OUT/'desktop-saved.png'))
    # An unsupported active layer must visibly block vector mode, not vanish.
    page.get_by_label('Видимость: Advanced label').check();page.locator('.maplibre-blocked').get_by_text('Advanced label',exact=False).wait_for();page.get_by_role('button',name='Вернуться к серверному PNG').click();wait_png(page)
    page.get_by_label('Видимость: Advanced label').uncheck()
   assert page.evaluate('document.documentElement.scrollWidth<=innerWidth+1') and not errors,errors
   page.close()
  browser.close()
print('ACTUAL AGGREGATE MAPLIBRE PASS: combined PBF only, two drawn layers, native PNG color equivalence, paint-only update and saved reload, no silent fallback, mobile DPR2 (software WebGL)')
