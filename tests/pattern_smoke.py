"""Optional real CPU/GPU/HTTP/React smoke (Python Pillow + Playwright).
Run with PATTERN_BINARY and PATTERN_WEB_DIST if using a non-default build.
Uses temporary local synthetic geography; no outside requests.
"""
import io,json,math,os,socket,subprocess,tempfile,time,urllib.request,urllib.parse,zipfile
from pathlib import Path
from contextlib import contextmanager
from PIL import Image,ImageChops
root=Path(__file__).resolve().parents[1]
binary=Path(os.environ.get('PATTERN_BINARY',root/'target/debug/map-tile-render-gpu')).resolve()
webdist=Path(os.environ.get('PATTERN_WEB_DIST',root/'web/dist')).resolve()
shots=Path(os.environ.get('PATTERN_SHOTS','/tmp/map-pattern-shots'));shots.mkdir(exist_ok=True)
SVG=b'<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><path d="M10 50 L32 10 L54 50 Z" fill="#52834b" stroke="#244e32" stroke-width="3"/></svg>'

def get(url):
 with urllib.request.urlopen(url,timeout=60) as r:return r.read()
def post(url,body,kind):
 with urllib.request.urlopen(urllib.request.Request(url,data=body,headers={'content-type':kind}),timeout=60) as r:return r.read()
@contextmanager
def server(conf,store,engine='cpu'):
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 base=f'http://127.0.0.1:{port}'; env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') and 'OPENAI' not in k}
 env.update(MAP_CONFIG=str(conf),MAP_PATTERNS_DIR=str(store),MAP_BIND=f'127.0.0.1:{port}',MAP_WEB_DIST=str(webdist),MAP_RENDERER=engine,MAP_GPU_BACKEND='vulkan',RUST_LOG='warn')
 log=shots/(engine+'-backend.log')
 with log.open('w') as f:
  p=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=f,stderr=f)
  try:
   for _ in range(120):
    if p.poll() is not None:raise RuntimeError(log.read_text())
    try: health=json.loads(get(base+'/healthz'));break
    except Exception:time.sleep(.25)
   else:raise RuntimeError('backend did not start '+log.read_text())
   assert health['style_features']['pattern'];yield base,health
  finally:p.terminate();p.wait(timeout=20)

def vertex_ui(page,canvas,dialog,w):
 # Real built-editor gesture: rotated open path, isolated endpoint move, history,
 # insertion/removal, keyboard and precise coordinate controls, editable import.
 page.get_by_label('Фигура').select_option('path')
 canvas.scroll_into_view_if_needed();box=canvas.bounding_box();x,y=box['x'],box['y']
 page.mouse.move(x+45,y+45);page.mouse.down()
 for dx,dy in [(100,60),(140,120),(180,140)]:page.mouse.move(x+dx,y+dy)
 page.mouse.up()
 dialog.get_by_label('Список фигур').get_by_role('button').filter(has_text='Свободный контур').click()
 dialog.get_by_label('Поворот, °',exact=True).fill('20')
 dialog.get_by_role('button',name='Вершины',exact=True).click()
 vertex=dialog.get_by_label('Вершина SVG');vertex.select_option('0')
 points=canvas.locator('[data-vertex-index]');count=points.count();assert count>=3
 path=canvas.locator('[data-shape-id] > path').first
 original=path.get_attribute('d')
 canvas.scroll_into_view_if_needed();grip=canvas.locator('[data-vertex-index="0"] circle').first.bounding_box()
 gx,gy=grip['x']+grip['width']/2,grip['y']+grip['height']/2
 if w<850:
  cdp=page.context.new_cdp_session(page);assert page.evaluate('navigator.maxTouchPoints>0')
  cdp.send('Input.dispatchTouchEvent',{'type':'touchStart','touchPoints':[{'x':gx,'y':gy}]})
  cdp.send('Input.dispatchTouchEvent',{'type':'touchMove','touchPoints':[{'x':gx+12,'y':gy+7}]})
  cdp.send('Input.dispatchTouchEvent',{'type':'touchEnd','touchPoints':[]});cdp.detach()
 else:
  page.mouse.move(gx,gy);page.mouse.down();page.mouse.move(gx+12,gy+7,steps=4);page.mouse.up()
 page.wait_for_function("(old)=>document.querySelector('.svg-edit-canvas [data-shape-id] > path')?.getAttribute('d')!==old",arg=original)
 edited=path.get_attribute('d');assert edited!=original and points.count()==count
 dialog.get_by_role('button',name='Отменить',exact=True).click();assert path.get_attribute('d')==original
 dialog.get_by_role('button',name='Повторить',exact=True).click();assert path.get_attribute('d')==edited
 vertex.select_option('0');dialog.get_by_role('button',name='Добавить точку',exact=True).click();assert points.count()==count+1
 dialog.get_by_role('button',name='Удалить точку',exact=True).click();assert points.count()==count and path.get_attribute('d')==edited
 x_input=dialog.get_by_label('X вершины',exact=True);target=float(x_input.input_value())+1
 x_input.fill(str(target));assert abs(float(x_input.input_value())-target)<.04
 canvas.scroll_into_view_if_needed();canvas.focus();page.keyboard.press('ArrowRight')
 assert abs(float(x_input.input_value())-(target+1))<.04
 final_d=path.get_attribute('d');final_transform=path.get_attribute('transform')
 with page.expect_download() as result:dialog.get_by_role('button',name='Скачать SVG',exact=True).click()
 exported=result.value.path().read_bytes();assert b'rotate(20 ' in exported and b' onload=' not in exported
 field=dialog.get_by_label('Редактируемый SVG',exact=True)
 field.set_input_files({'name':'edited.svg','mimeType':'image/svg+xml','buffer':exported})
 dialog.get_by_role('status').filter(has_text='Редактируемый SVG открыт').wait_for()
 assert path.get_attribute('d')==final_d and path.get_attribute('transform')==final_transform
 bad=b'<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64"><path stroke="#000000" fill="none" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" d="M1 1 L3 3" onload="window.__svgInjected=1"/></svg>'
 field.set_input_files({'name':'bad.svg','mimeType':'image/svg+xml','buffer':bad})
 dialog.get_by_role('status').filter(has_text='SVG не входит в редактируемый набор').wait_for()
 assert path.get_attribute('d')==final_d and not page.evaluate('window.__svgInjected')
 assert page.evaluate('document.documentElement.scrollWidth===innerWidth')
 print('REAL SVG vertices: rotated pointer/touch, undo/redo, insert/remove, keyboard, editable round-trip',w,'OK',flush=True)

def ui(base):
 from playwright.sync_api import sync_playwright
 with sync_playwright() as pw:
  browser=pw.chromium.launch(executable_path=os.environ.get('PATTERN_CHROMIUM','/usr/bin/chromium'),args=['--no-sandbox','--disable-dev-shm-usage'])
  for w,h in [(1366,800),(390,844)]:
   page=browser.new_page(viewport={'width':w,'height':h},color_scheme='light',has_touch=w<850);errors=[];page.on('pageerror',lambda e:errors.append(str(e)));page.set_default_timeout(120000)
   page.goto(base,wait_until='domcontentloaded');page.locator('#health[data-status=ok]').wait_for();page.wait_for_function("document.querySelectorAll('.layer-row').length>=6");page.wait_for_function("document.querySelector('#tileStatus')?.innerText.includes('PNG') && /[1-9]\\d* получено/.test(document.querySelector('#tileStatus').innerText)",timeout=120000)
   if w<850:page.get_by_role('button',name='Слои',exact=True).first.click()
   page.locator('.layer-name').filter(has_text='Лес и парки').click()
   page.get_by_role('button',name='Создать / загрузить узор').click();dialog=page.get_by_role('dialog',name='Редактор узора');assert dialog.is_visible()
   page.get_by_role('button',name='Очистить').click();canvas=page.get_by_label('Холст узора');r=canvas.bounding_box();page.mouse.move(r['x']+20,r['y']+20);page.mouse.down();page.mouse.move(r['x']+100,r['y']+110,steps=6);page.mouse.up()
   page.get_by_label('Фигура').select_option('line');page.mouse.move(r['x']+105,r['y']+40);page.mouse.down();page.mouse.move(r['x']+200,r['y']+180,steps=6);page.mouse.up()
   vertex_ui(page,canvas,dialog,w)
   with page.expect_response(lambda r:r.url.endswith('/patterns') and r.status==200,timeout=30000):page.get_by_role('button',name='Проверить и сохранить').click()
   page.get_by_alt_text('Проверенный узор').wait_for();page.wait_for_function("document.querySelector('img[alt=\"Проверенный узор\"]').naturalWidth>0")
   page.screenshot(path=str(shots/f'modal-{w}.png'));assert page.evaluate('document.documentElement.scrollWidth===innerWidth')
   page.get_by_role('button',name='Выбрать узор').click();opts=page.locator('.pattern-options');opts.get_by_label('Интервал, px',exact=True).fill('8');opts.get_by_label('Поворот, °',exact=True).fill('37');opts.get_by_label('Непрозрачность',exact=True).fill('.8')
   with page.expect_response(lambda r:'/tiles/forest/' in r.url and 'style=' in r.url and r.status==200,timeout=120000) as changed:page.get_by_role('button',name='Применить',exact=True).click()
   style=json.loads(urllib.parse.parse_qs(urllib.parse.urlparse(changed.value.url).query)['style'][0]);assert style['pattern']['angle']==37 and style['pattern']['gap']==8 and style['pattern']['opacity']==.8
   page.screenshot(path=str(shots/f'applied-{w}.png'));assert not errors,errors
   # Actual JPEG UI import uses raw image/jpeg and normalized PNG.
   page.get_by_role('button',name='Заменить узор').click();page.get_by_role('button',name='Загрузить SVG/PNG/JPEG').click();buf=io.BytesIO();Image.new('RGB',(16,8),(10,100,170)).save(buf,format='JPEG');page.get_by_label('Файл узора').set_input_files({'name':'test.jpg','mimeType':'image/jpeg','buffer':buf.getvalue()})
   with page.expect_response(lambda r:r.url.endswith('/patterns') and r.status==200,timeout=30000):page.get_by_role('button',name='Проверить и сохранить').click()
   page.get_by_alt_text('Проверенный узор').wait_for();page.get_by_role('button',name='Закрыть редактор').click();assert not errors;page.close();print('REAL REACT',w,'OK',flush=True)
  browser.close()

def png(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
def same(a,b):return a.tobytes()==b.tobytes()
with tempfile.TemporaryDirectory() as work:
 t=Path(work);store=t/'assets';store.mkdir()
 with server(root/'config.json',store) as (base,_):
  symbol=json.loads(post(base+'/patterns',SVG,'image/svg+xml'));assert png(get(base+'/patterns/'+symbol['asset_id'])).size==(256,256)
  if os.environ.get("PATTERN_SKIP_UI")!="1":ui(base)
 # Actual adjacent tiles, WMS and archive all consume the configured symbol.
 O=20037508.342789244;z=2;tx=1;ty=1;span=2*O/2**z
 bound=(-span,0.,span,span)
 def ll(x,y):
  xx=bound[0]+x*span/256;yy=bound[3]-y*span/256;return [180*xx/O,180/math.pi*math.atan(math.sinh(math.pi*yy/O))]
 def ring(pts):return [ll(x,y) for x,y in pts]
 geo={'type':'FeatureCollection','features':[{'type':'Feature','properties':{},'geometry':{'type':'Polygon','coordinates':[ring([(10,10),(500,10),(500,240),(10,240),(10,10)]),ring([(230,100),(230,160),(280,160),(280,100),(230,100)])]}},{'type':'Feature','properties':{},'geometry':{'type':'Point','coordinates':ll(100,50)}}]}
 (t/'poly.geojson').write_text(json.dumps(geo));style={'fill':[0,0,0,0],'stroke':[0,0,0,0],'width':0,'point':[0.8,0.2,0.1,1],'radius':4,'generalize':False,'pattern':{'asset_id':symbol['asset_id'],'size':19.,'gap':5.,'angle':37.,'opacity':1.}}
 conf={'renderer':'auto','view':{'lon':0,'lat':35,'zoom':2},'layers':[{'id':'poly','title':'Poly','kind':'geojson','path':'poly.geojson','style':style}]};(t/'config.json').write_text(json.dumps(conf))
 with server(t/'config.json',store) as (base,_):
  urls=[f'/tiles/poly/2/{x}/1.png?renderer=cpu' for x in [1,2]];a,b=[get(base+u) for u in urls];ia,ib=png(a),png(b)
  stitched=Image.new('RGBA',(512,256));stitched.paste(ia,(0,0));stitched.paste(ib,(256,0));assert ia.getpixel((250,120))[3]==0 and ib.getpixel((10,120))[3]==0 and stitched.getbbox()
  q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',LAYERS='poly',STYLES='',SRS='EPSG:3857',BBOX=','.join(map(str,bound)),WIDTH=512,HEIGHT=256,FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu'))
  wms=png(get(base+'/wms?'+q));stitched.save(shots/'stitched.png');wms.save(shots/'wms.png');
  # WMS may retain invisible RGB at round-to-zero alpha in old renderer.
  # Compare exact visible RGBA, including every alpha value.
  assert all(a==b or (a[3]==0 and b[3]==0) for a,b in zip(stitched.getdata(),wms.getdata())), 'WMS differs visibly from exact XYZ mosaic'
  body={'zoom':2,'tile_range':{'x_min':1,'x_max':2,'y_min':1,'y_max':1},'layers':[{'id':'poly','style':style}],'renderer':'cpu'}
  with zipfile.ZipFile(io.BytesIO(post(base+'/exports/xyz',json.dumps(body).encode(),'application/json'))) as arc:
   tiles=[arc.read(n) for n in arc.namelist() if n.endswith('.png')];assert len(tiles)==2;assert {a,b}==set(tiles)
  stitched.save(shots/'stitched.png');print('REAL XYZ, WMS and ZIP parity; hole empty',flush=True)
 gpu_started=False
 try:
  with server(t/'config.json',store,'gpu') as (base,health):
   gpu_started=True;assert health['gpu_available'];aa,bb=[get(base+u.replace('renderer=cpu','renderer=gpu')) for u in urls];ga,gb=png(aa),png(bb)
   assert same(ib,gb)
   # Explicit point forces real GPU geometry. Antialiasing can differ around its edge only.
   ca,ga2=ia.copy(),ga.copy();ca.paste((0,0,0,0),(90,40,111,61));ga2.paste((0,0,0,0),(90,40,111,61));assert same(ca,ga2);assert all(abs(a-b)<=1 for a,b in zip(ia.getpixel((100,50)),ga.getpixel((100,50))));assert ia.getpixel((100,50))==(204,51,26,255)
   print('GPU geometry invoked; all pattern pixels outside point AA border equal',health['adapter'],flush=True)
 except Exception as e:
  if gpu_started or os.environ.get('REQUIRE_GPU')=='1':raise
  print('GPU smoke unavailable:',e,flush=True)
