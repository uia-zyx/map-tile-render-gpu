"""Actual built React in Chromium with a deterministic read-only API fixture.
Run alongside native data_connections_browser_smoke.mjs for real PostGIS/GPKG.
"""
from http.server import SimpleHTTPRequestHandler,ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlparse
from playwright.sync_api import sync_playwright
import copy,json,os,sys,threading

ROOT=Path(sys.argv[1] if len(sys.argv)>1 else 'web/dist').resolve()
OUT=Path(sys.argv[2] if len(sys.argv)>2 else '/tmp/data-workspace-linear-shots');OUT.mkdir(parents=True,exist_ok=True)
style={'fill':[.56,.7,.5,.75],'stroke':[.19,.28,.19,1],'point':[.24,.39,.2,1],'width':1.2,'radius':3,'generalize':True}
layers=[dict(id=f'configured-{i}',title=f'Набор данных {i}',kind='vector',visible=True,opacity=1,min_zoom=0,max_zoom=22,style=style) for i in range(1,10)]
initial={'title':'Рабочий проект','view':{'lon':37.6,'lat':54.2,'zoom':13},'sources':[dict(kind='configured',id=f'source-{i}',layer_id=f'configured-{i}') for i in range(1,9)],'nodes':[dict(kind='layer',id='map-layer',title='Точки',source_id='source-1',min_zoom=0,max_zoom=22,visible=True,opacity=1,style=style)]}
active=copy.deepcopy(initial)
catalog={'sources':[{'id':'database-a','title':'Основные данные','tables':[{'id':'points','schema':'public','table':'points','geometry_column':'geom'}]},{'id':'database-b','title':'Архив','tables':[{'id':'roads','schema':'public','table':'roads','geometry_column':'geom'}]}],'trees':[]}
assets=[dict(path='data/local.geojson',size_bytes=800),dict(path='images/elevation.tif',size_bytes=256000)]
writes=[];uploads=[];probes=[]
class Handler(SimpleHTTPRequestHandler):
 def __init__(self,*args,**kw):super().__init__(*args,directory=str(ROOT),**kw)
 def log_message(self,*args):pass
 def j(self,obj,status=200):
  data=json.dumps(obj,ensure_ascii=False).encode();self.send_response(status);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(data)));self.end_headers();self.wfile.write(data)
 def get_active(self):return dict(applied=True,id='p',active=active,revision='fixture-1')
 def do_GET(self):
  path=urlparse(self.path).path;p='/api/projects/p'
  if path=='/api/projects':return self.j(dict(enabled=True,projects=[dict(id='p',title=active['title'])]))
  if path==p:return self.j(self.get_active())
  if path==p+'/layers':return self.j([dict(layers[0],id='map-layer',title='Точки')])
  if path==p+'/healthz':return self.j(dict(status='ok',backend='cpu',gpu_available=False,view=active['view'],style_features={}))
  if path==p+'/available-sources':return self.j(dict(configured=layers,catalog=catalog))
  if path==p+'/assets':return self.j(dict(assets=assets))
  if path==p+'/catalog/database-a/points':return self.j(dict(schema='public',table='points',geometry_column='geom',geometry_type='Point',srid=3857,columns=[dict(name='id',pg_type='text',kind='text',nullable=False,operators=['eq','ne'])]))
  if path.startswith('/api/catalog/connections/'):
   id=path.split('/')[-2];probes.append(id);table='points' if id=='database-a' else 'roads'
   return self.j(dict(id=id,status='ready' if id=='database-a' else 'unavailable',query_mode='read_only',tables=[dict(id=table,status='ready',geometry_type='Point',srid=3857) if id=='database-a' else dict(id=table,status='not_checked')],elapsed_ms=1))
  if path=='/terrain/status':return self.j(dict(enabled=False,sources=[],max_cells=1000,max_bytes=1000,max_seconds=1,download_only=True,tools=[]))
  if path.startswith('/api/') or path.startswith('/terrain/'):return self.j(dict(error='fixture route not configured'),404)
  if path=='/studio':self.path='/index.html'
  return super().do_GET()
 def do_POST(self):
  path=urlparse(self.path).path
  raw=self.rfile.read(int(self.headers['Content-Length']))
  if path=='/api/projects/p/terrain/dem/import':
   assert urlparse(self.path).query=='name=elevation.tif&units=metres'
   assert raw==b'fixture elevation bytes' # native physical TIFF validation is tested separately
   uploads.append('explicit-dem')
   item=dict(path='images/dem/elevation-1234567890abcdef.tif',size_bytes=len(raw),created=True,metadata=dict(kind='dem',width=8,height=8,bands=1,bounds_wgs84=[1,1,2,2],target_epsg=32631,units='metres',min_elevation=100,max_elevation=101));assets.append(item);return self.j(item)
  if path!='/api/projects/p/assets/import':return self.j(dict(error='unconfigured'),404)
  if urlparse(self.path).query=='name=elevation.tif':return self.j(dict(error='single numeric elevation band: use explicit DEM import and confirm metres'),400)
  uploads.append(json.loads(raw))
  item=dict(path='data/new-vector.geojson',size_bytes=len(raw),created=True,metadata=dict(kind='vector',geometry_type='Point',feature_count=1,crs='EPSG:4326'));assets.append(item);return self.j(item)
 def do_PUT(self):
  global active
  assert urlparse(self.path).path=='/api/projects/p'
  active=json.loads(self.rfile.read(int(self.headers['Content-Length'])));writes.append(copy.deepcopy(active));return self.j(self.get_active())

server=ThreadingHTTPServer(('127.0.0.1',0),Handler)
threading.Thread(target=server.serve_forever,daemon=True).start()
url=f'http://127.0.0.1:{server.server_port}/studio?project=p&workspace=data'
def layout(page):
 return page.evaluate("""() => {
 const main=document.querySelector('.data-workspace-linear'), selectors=['.store-explorer','.data-sources-section','.data-files-section','.data-add-section','.data-terrain-section','.data-layer-diagnostics'];
 const boxes=selectors.map(s=>document.querySelector(s).getBoundingClientRect());const mainBox=main.getBoundingClientRect();
 return {ordered:boxes.every((r,i)=>i===0||r.top>=boxes[i-1].bottom-1),wide:boxes.every((r,i)=>r.width>=(i>=1&&i<=3?document.querySelector('.data-workflow').clientWidth:document.querySelector('.data-workspace-grid').clientWidth)*.9),noHorizontal:main.scrollWidth<=main.clientWidth+1&&document.documentElement.scrollWidth<=innerWidth+1,inner:[...main.querySelectorAll('.data-source-list,.data-file-list,.data-connection-tables,.structure-content,.project-picker')].every(e=>e.scrollHeight<=e.clientHeight+1||!['auto','scroll'].includes(getComputedStyle(e).overflowY))};
 }""")
with sync_playwright() as pw:
 browser=pw.chromium.launch(executable_path=os.environ.get('CHROME_PATH','/usr/bin/chromium'),args=['--no-sandbox','--disable-dev-shm-usage'])
 ctx=browser.new_context(viewport={'width':1440,'height':900},color_scheme='dark',locale='ru-RU');page=ctx.new_page();errors=[];page.on('pageerror',lambda e: errors.append(str(e)))
 page.goto(url);page.locator('.store-explorer').wait_for();assert not page.locator('.data-advanced-workflow').evaluate('e=>e.open');page.locator('.data-advanced-workflow>summary').click();page.locator('.data-source-row').first.wait_for()
 page.get_by_role('button',name='Настройки',exact=True).click()
 page.get_by_role('button',name='Проверить все подключения').click()
 page.get_by_text('Подключение работает',exact=True).wait_for();page.get_by_text('База недоступна',exact=True).wait_for()
 page.locator('[data-source="database-a"] summary').click()
 page.locator('[data-source="database-b"] summary').click()
 assert page.locator('[data-source="database-b"] [data-table="roads"] button').is_disabled()
 page.locator('[data-source="database-a"] [data-table="points"] button').click()
 page.wait_for_function("document.querySelector('select[aria-label=\"Разрешённый источник\"]')?.value==='database-a'")
 page.locator('.data-source-row').first.wait_for()
 assert all(layout(page).values()),layout(page)
 assert page.locator('.data-source-row').count()==6
 assert page.get_by_role('button',name='Удалить источник source-1').is_disabled()
 page.screenshot(path=str(OUT/'data-linear-desktop.png'))
 page.locator('.data-sources-section').get_by_role('button',name='Следующая страница').click();assert page.locator('.data-source-row').count()==2
 page.get_by_label('Поиск по источникам').fill('source-8');assert page.locator('.data-source-row').count()==1
 page.get_by_role('button',name='Удалить источник source-8').click()
 assert page.get_by_text('Источники не найдены',exact=True).is_visible()
 page.get_by_label('Поиск по источникам').fill('')
 page.get_by_label('Алиас источника').fill('points-db')
 page.get_by_role('button',name='Добавить источник',exact=True).click()
 page.locator('[data-source-row="points-db"] .data-source-info').wait_for()
 page.get_by_role('button',name='Добавить на карту').click()
 assert page.get_by_role('button',name='Удалить источник points-db').is_disabled()
 page.locator('.data-source-info').get_by_text('public.points',exact=True).wait_for()
 page.get_by_label('Файл данных проекта').set_input_files({'name':'new-vector.geojson','mimeType':'application/geo+json','buffer':json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','properties':{},'geometry':{'type':'Point','coordinates':[1,1]}}]}).encode()})
 page.get_by_role('button',name='Загрузить в библиотеку',exact=True).click()
 page.locator('.data-file-list').get_by_text('new-vector.geojson',exact=True).wait_for()
 page.get_by_label('Алиас источника').fill('uploaded-source')
 page.get_by_role('button',name='Добавить источник',exact=True).click()
 page.get_by_role('button',name='Сохранить данные',exact=True).click()
 page.wait_for_function('document.querySelector(".project-notice-bar")?.textContent.includes("Изменения сохранены")')
 assert len(writes)==1 and len(uploads)==1 and probes==['database-a','database-b'],(writes,probes)
 assert 'source-8' not in [s['id'] for s in active['sources']]
 assert any(s.get('source_id')=='database-a' for s in active['sources'])
 assert any(s.get('path')=='data/new-vector.geojson' for s in active['sources'])
 assert any(n['source_id']=='points-db' for n in active['nodes'])
 page.get_by_label('Файл данных проекта').set_input_files({'name':'elevation.tif','mimeType':'image/tiff','buffer':b'fixture elevation bytes'})
 page.get_by_role('button',name='Загрузить в библиотеку',exact=True).click()
 page.get_by_role('alert').get_by_text('Один числовой канал.',exact=False).wait_for()
 page.get_by_role('checkbox',name='Загрузить как модель высот (ЦМР)').check()
 page.screenshot(path=str(OUT/'data-explicit-dem.png'))
 page.get_by_role('button',name='Добавить модель высот',exact=True).click()
 page.locator('.data-file-list').get_by_text('elevation-1234567890abcdef.tif',exact=True).wait_for()
 assert uploads[-1]=='explicit-dem'
 assert page.get_by_label('Разрешённый источник').input_value()=='images/dem/elevation-1234567890abcdef.tif'
 page.get_by_role('button',name='Создать рельеф',exact=True).click()
 page.get_by_role('dialog',name='Рельеф карты').wait_for()
 page.get_by_role('button',name='Закрыть инструмент карты').click()
 page.locator('.data-workspace-linear').evaluate('(e)=>e.scrollTop=0')
 page.screenshot(path=str(OUT/'data-linear-desktop-saved.png'))
 assert not errors,errors;ctx.close()
 ctx=browser.new_context(viewport={'width':390,'height':844},is_mobile=True,has_touch=True,color_scheme='light',locale='en-US')
 page=ctx.new_page();page.on('pageerror',lambda e: errors.append(str(e)));page.goto(url)
 page.locator('.store-explorer').wait_for();assert not page.locator('.data-advanced-workflow').evaluate('e=>e.open');page.locator('.data-advanced-workflow>summary').click();page.locator('.data-source-row').first.wait_for();assert all(layout(page).values()),layout(page)
 assert page.get_by_label('Search sources').count()==1
 page.screenshot(path=str(OUT/'data-linear-mobile-en.png'))
 page.locator('.data-files-section').scroll_into_view_if_needed();page.screenshot(path=str(OUT/'data-linear-mobile-files.png'))
 page.get_by_role('button',name='Settings',exact=True).click()
 page.locator('.connections-panel').scroll_into_view_if_needed();page.screenshot(path=str(OUT/'data-linear-mobile-connections.png'))
 assert not errors,errors;ctx.close();browser.close()
server.shutdown()
print('DATA WORKSPACE LINEAR PASS: desktop/mobile RU/EN full-width ordered sections, single scroll, search/pagination, unused-delete and used guard, DB health/selection, upload, source/layer save, terrain/settings entry point; mocked API explicitly')
