"""Built React + Chromium shared store UI, using a synthetic API contract.
No actual import, PostGIS, DEM validation or GPU is performed.
Run: CHROME_PATH=/usr/bin/chromium python tests/store_explorer_browser_smoke.py web/dist /tmp/store-explorer-shots
"""
from playwright.sync_api import sync_playwright,expect
from base64 import b64decode
from pathlib import Path
from http.server import SimpleHTTPRequestHandler,ThreadingHTTPServer
from urllib.parse import urlparse
from threading import Thread
import json,os,copy,sys,time
dist=Path(sys.argv[1] if len(sys.argv)>1 else 'web/dist').resolve()
class Static(SimpleHTTPRequestHandler):
 def __init__(self,*a,**kw):super().__init__(*a,directory=str(dist),**kw)
 def do_GET(self):
  if urlparse(self.path).path in ('/studio','/'):self.path='/index.html'
  return super().do_GET()
 def log_message(self,*a):pass
server=ThreadingHTTPServer(('127.0.0.1',0),Static);Thread(target=server.serve_forever,daemon=True).start()
base=f'http://127.0.0.1:{server.server_port}'
out=Path(sys.argv[2] if len(sys.argv)>2 else '/tmp/store-explorer-shots');out.mkdir(parents=True,exist_ok=True)
baseline=os.environ.get('MAP_UI_BASELINE')=='1'
style=dict(fill=[.54,.72,.44,.8],stroke=[.18,.25,.23,1],point=[.38,.22,.11,1],width=1.5,radius=5,generalize=True)
layerdefs=[('land','Земная поверхность','Polygon','postgis'),('roads','Дороги','LineString','postgis'),('places','Населённые пункты','Point','postgis'),('photo','Снимок','Raster','raster')]
layers=[dict(id=id,title=title,kind=kind,geometry_type=typ,style=copy.deepcopy(style) if kind!='raster' else None,min_zoom=0,max_zoom=22,visible=True,opacity=1,source_id='fixture-db',table_id=id,queryable=True,attributes_queryable=True,field_hints=[{'name':'name','types':['String']},{'name':'category','types':['String']}]) for id,title,typ,kind in layerdefs]
sources=[dict(kind='configured',id='source-'+l['id'],layer_id=l['id']) for l in layers]
nodes=[dict(kind='layer',id=l['id'],title=l['title'],source_id='source-'+l['id'],style=copy.deepcopy(style),visible=True,opacity=1,min_zoom=0,max_zoom=22) for l in layers]
project=dict(title='Очень длинное название проекта: подробная топографическая карта с несколькими источниками геоданных',view={'lon':37.6,'lat':55.75,'zoom':14},sources=sources,nodes=nodes)
tables=[dict(id=id,schema='fixture',table=id,geometry_column='geom') for id,_,_,kind in layerdefs if kind=='postgis']
catalog=dict(sources=[dict(id='fixture-db',title='Тестовая база',tables=tables)],trees=[])
features={k:True for k in ('raster_display','style_expressions','symbol_passes','polygon_fills','linked_styles','project_palettes','labels','curved_labels','dash','casing','symbol','hatch','pattern','point_asset','point_outline','feature_fill','spatial_mask','civil_symbols','shared_overlap','composite_batch','composite_preview','partial_composite','layer_blend','vector_mvt','road_network','line_grade','line_options')}
features.update(max_composite_layers=32,max_shared_layers=32)
health=dict(status='ok',backend='cpu',adapter='CPU fixture',gpu_available=False,oblique3d=True,view=project['view'],style_features=features,attribution='Synthetic UI fixture — not a surveyed map')
columns=[dict(name='name',pg_type='text',kind='text',nullable=True,operators=['eq','ne','is_null','is_not_null']),dict(name='category',pg_type='text',kind='text',nullable=False,operators=['eq','ne','is_null','is_not_null']),dict(name='height',pg_type='float8',kind='number',nullable=True,operators=['eq','ne','lt','lte','gt','gte','is_null','is_not_null'])]
png=b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZsAAAAASUVORK5CYII=')
calls=[]
state=copy.deepcopy(project)
fail_layers=False
fail_projects=False
search_fixture=False
def store_file(path,name,kind,ready=True):
 token='store:'+path;return dict(id=token,path=token,name=name,kind=kind,size_bytes=32768,ready=ready,import_required=not ready)
original_store=[store_file('vector/city.geojson','city.geojson','geojson'), store_file('vector/parks.geojson','parks.geojson','geojson'),store_file('raster/terrain.tif','terrain.tif','geotiff'),store_file('vector/world.osm.pbf','world.osm.pbf','osm_pbf',False)]
original_store.append(store_file("data/новая карта & sample.pbf","новая карта & sample.pbf",'osm_pbf',False))
original_store.append(store_file('data/ready.mbtiles','ready.mbtiles','mbtiles'))
original_store += [store_file(f'data/batch/item-{i:02}.geojson',f'item-{i:02}.geojson','geojson') for i in range(30)]
store=copy.deepcopy(original_store)
def route(r):
 global state
 q=r.request;u=urlparse(q.url);path=u.path
 if u.netloc!=urlparse(base).netloc:r.abort();return
 prefix='/api/projects/audit';rest=path[len(prefix):] if path.startswith(prefix) else path
 if search_fixture and path=='/search/places/status':r.fulfill(json={'enabled':True,'mode':'public','reason':'ready','providers':{'nominatim':'custom','photon':'public'},'default_provider':'photon'});return
 if search_fixture and path=='/search/places':
  calls.append(('SEARCH',q.post_data_json));r.fulfill(json={'results':[{'name':'Tula fixture','lat':54.2,'lon':37.6,'bbox':None}],'attribution':'© OpenStreetMap contributors'});return
 if path=='/api/store/files':
  if q.method=='POST':
   from urllib.parse import parse_qs
   name=parse_qs(u.query)['name'][0]
   assert q.post_data_buffer==b'{"type":"FeatureCollection","features":[]}'
   item=store_file('data/'+name,name,'geojson');store.append(item);calls.append(('UPLOAD',name));r.fulfill(json=item);return
  # Explorer must never fetch the legacy full recursive inventory.
  raise AssertionError('unexpected legacy catalog request')
 if path=='/api/store/browse':
  from urllib.parse import parse_qs
  params=parse_qs(u.query);folder=params.get('folder',[''])[0];term=params.get('q',[''])[0].lower();after=params.get('after',[None])[0];limit=int(params['limit'][0]);assert limit==12
  entries={}
  for f in store:
   relative=f['path'][6:]
   if term:
    if term in relative.lower():entries['f:'+f['path']]={'kind':'file','file':f}
    continue
   prefix=folder+'/' if folder else ''
   if not relative.startswith(prefix):continue
   tail=relative[len(prefix):];first,sep,_=tail.partition('/')
   if sep:entries['d:'+prefix+first]={'kind':'folder','name':first,'path':prefix+first}
   else:entries['f:'+f['path']]={'kind':'file','file':f}
  ordered=sorted(entries);keys=[x for x in ordered if after is None or x>after];page=keys[:limit];calls.append(('LIST',folder,term,after,len(page)))
  r.fulfill(json={'entries':[entries[x] for x in page],'total':len(ordered),'next_cursor':page[-1] if len(keys)>limit else None});return
 if path=='/api/store/mbtiles/inspect':
  r.fulfill(json={'kind':'raster','format':'png','tile_size':256,'min_zoom':2,'max_zoom':2});return
 if path=='/api/store/pbf/resolve':
  from urllib.parse import parse_qs
  token=parse_qs(u.query)['path'][0];calls.append(('RESOLVE',token));r.fulfill(json={'prepared':None if token.startswith('store:data/') else {'generation':'test-generation','match_kind':'merged_input','tables':[{'source_id':'fixture-db','table_id':'roads','geometry_type':'line'}]}});return
 if path=='/api/projects':
  if fail_projects:r.fulfill(status=503,json={});return
  r.fulfill(json={'enabled':True,'projects':[{'id':'audit','title':project['title']}],'presets':[]});return
 if path==prefix:
  if q.method=='PUT':
   time.sleep(.5) # A real save can outlast the previous success notification.
   state=q.post_data_json;calls.append(('PUT',copy.deepcopy(state)))
  r.fulfill(json={'id':'audit','active':state,'applied':True,'revision':'a'*64});return
 if rest=='/vector-snapshot':r.fulfill(json={'state':'idle'});return
 if rest=='/vector-snapshot/plan' and q.method=='POST':
  request=q.post_data_json;calls.append(('SNAPSHOT_PLAN',request));r.fulfill(json={'scope':'all_available_filtered_source_rows','layer_count':len(request['layer_ids']),'available_bytes':16*1024**3,'reserve_bytes':5*1024**3,'operator_max_bytes':8*1024**3,'requested_max_bytes':request['max_bytes'],'unsupported_layers':[],'source_rows_estimate':3,'source_relation_bytes_estimate':1024});return
 if rest=='/healthz':r.fulfill(json=health);return
 if rest=='/layers':
  if fail_layers:r.fulfill(status=503,json={});return
  data=[]
  for l in layers:
   n=next((x for x in state['nodes'] if x['id']==l['id']),None)
   if n:data.append({**l,**{'style':n['style'] if l['kind']!='raster' else None,'title':n['title'],'filter':n.get('filter')}})
  r.fulfill(json=data);return
 if rest=='/available-sources':r.fulfill(json={'configured':layers+[dict(layers[0],id=f'fixture-{i}',title=f'Длинное рабочее название источника данных номер {i} с пояснением') for i in range(41)],'catalog':catalog,'manual_sql':True});return
 if rest=='/assets':r.fulfill(json={'assets':[{'path':'data/uploads/local.geojson','size_bytes':1500}]});return
 if rest=='/api/catalog':r.fulfill(json=catalog);return
 if rest.startswith(('/catalog/fixture-db/','/api/catalog/fixture-db/')):
  id=rest.rsplit('/',1)[1]
  if id in ['land','roads','places']:
   l=next(x for x in layers if x['id']==id)
   r.fulfill(json=dict(id=id,schema='fixture',table=id,geometry_column='geom',geometry_type=l['geometry_type'],srid=3857,columns=columns));return
 if rest.startswith('/composite/') or rest.startswith('/tiles/'):
  if q.method=='POST':calls.append(('PNG',q.post_data_json))
  r.fulfill(body=png,content_type='image/png');return
 if rest.startswith('/manual-query/validate'):
  calls.append(('SQL',q.post_data_json));r.fulfill(json={'executed':False,'filter':{'op':'eq','column':'name','value':'Fixture'},'template':{'sql':'SELECT * FROM fixture.places WHERE name=$1'}});return
 if rest.startswith(('/ai/','/wms/','/exports/','/history','/metatiles/','/patterns','/drawings','/features','/legend','/places/','/search','/terrain','/symbols','/api/')) or path.startswith('/api/'):r.fulfill(status=404,json={});return
 r.continue_()
def overflow(p):
 return p.evaluate("""()=>({doc:document.documentElement.scrollWidth-document.documentElement.clientWidth, mobile:(()=>{const el=document.querySelector('.map-mobile-bottom');if(!el||getComputedStyle(el).display==='none')return 0; const b=el.getBoundingClientRect();return Math.max(0,-b.left,b.right-innerWidth)})(), top:(()=>{const el=document.querySelector('.topbar-right');const b=el.getBoundingClientRect();return Math.max(0,b.right-innerWidth)})()})""")


with sync_playwright() as pw:
 browser=pw.chromium.launch(executable_path=os.environ.get('CHROME_PATH','/usr/bin/chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--disable-webgl','--disable-webgl2'])
 for width,height in [(1440,900),(390,844),(320,640)]:
  state=copy.deepcopy(project);store=copy.deepcopy(original_store);calls.clear()
  c=browser.new_context(viewport={'width':width,'height':height},color_scheme='dark');c.route('**/*',route);p=c.new_page();errors=[];p.on('pageerror',lambda e:errors.append(str(e)))
  p.goto(f'{base}/studio?project=audit&lang=ru&workspace=data&glass=on');p.locator('#health[data-status=ok]').wait_for(state='attached',timeout=90000)
  e=p.get_by_role('region',name='Хранилище файлов');e.wait_for();e.get_by_role('button',name='vector',exact=False).wait_for()
  if width<=480:
   expect(p.locator('.workspace-tab-label')).to_have_count(5)
   assert p.locator('.workspace-tab-label').evaluate_all("els=>els.every(e=>{const r=e.getBoundingClientRect(),b=e.closest('button').getBoundingClientRect();return r.left>=b.left-.5&&r.right<=b.right+.5&&r.height<=parseFloat(getComputedStyle(e).lineHeight)+1})"),width
  assert not p.locator('.data-advanced-workflow').evaluate('e=>e.open')
  p.screenshot(path=str(out/f'{width}-root.png'))
  # Native CDP archive smoke must open its parent disclosure before keyboard
  # input. Reproduce the actual browser interaction using this contract mock.
  snapshot=p.locator('.offline-vector-snapshot');snapshot.wait_for(state='attached')
  disclosure=snapshot.locator('xpath=ancestor::details[1]');assert not disclosure.evaluate('e=>e.open')
  disclosure.locator('summary').first.click();snapshot.wait_for(state='visible')
  budget=snapshot.locator('input[type=number]');budget.click();budget.press('ControlOrMeta+a');budget.press('1');budget.press('Tab');assert budget.input_value()=='1'
  snapshot.get_by_role('button',name='Проверить и оценить').click()
  snapshot.get_by_role('button',name='Создать кэш всей доступной территории').wait_for()
  assert any(call[0]=='SNAPSHOT_PLAN' and call[1]['max_bytes']==1024**3 and len(call[1]['layer_ids'])==3 for call in calls),calls
  p.screenshot(path=str(out/f'{width}-snapshot-budget.png'))
  disclosure.locator('summary').first.click()
  # Navigate a large folder without fetching every page, then back.
  e.get_by_role('button',name='data',exact=False).click();e.get_by_role('button',name='batch',exact=False).click()
  e.get_by_role('button',name='item-00.geojson',exact=False).wait_for();assert e.locator('.store-row').count()==12
  e.get_by_role('button',name='Следующая страница').click();e.get_by_role('button',name='item-12.geojson',exact=False).wait_for();assert e.locator('.store-row').count()==12
  # Saving a new layer must NOT throw the operator back to the root folder.
  item=e.get_by_role('button',name='item-12.geojson',exact=False);item.click()
  e.get_by_role('button',name='Добавить в проект').click();p.wait_for_function("()=>document.body.textContent.includes('Изменения сохранены.')")
  expect(item).to_have_attribute('aria-pressed','true');expect(e.get_by_role('navigation',name='Страницы файлов')).to_contain_text('2 / 3')
  expect(e.get_by_role('navigation',name='Путь к папке')).to_contain_text('batch');expect(e.get_by_role('button',name='Добавить в проект')).to_be_disabled()
  expect(e.locator('.store-selection')).to_contain_text('Подключён к проекту')
  assert any(call[0]=='PUT' and any(x.get('path')=='store:data/batch/item-12.geojson' for x in call[1]['sources']) for call in calls),calls
  p.screenshot(path=str(out/f'{width}-page-preserved.png'))
  e.get_by_role('button',name='Предыдущая страница').click();e.get_by_role('button',name='item-00.geojson',exact=False).wait_for()
  e.get_by_role('navigation',name='Путь к папке').get_by_role('button',name='store',exact=True).click()
  e.get_by_role('button',name='vector',exact=False).click()
  e.get_by_role('button',name='city.geojson',exact=False).click()
  assert e.get_by_role('button',name='Добавить в проект').is_enabled()
  p.screenshot(path=str(out/f'{width}-selected.png'))
  e.get_by_role('button',name='Добавить в проект').click()
  p.wait_for_function("()=>document.body.textContent.includes('Изменения сохранены.')")
  assert any(call[0]=='PUT' and any(x.get('path')=='store:vector/city.geojson' for x in call[1]['sources']) and any(x.get('source_id')=='city' for x in call[1]['nodes']) for call in calls),calls
  e=p.get_by_role('region',name='Хранилище файлов');expect(e.get_by_role('button',name='city.geojson',exact=False)).to_have_attribute('aria-pressed','true');expect(e.get_by_role('button',name='Добавить в проект')).to_be_disabled()
  expect(e.locator('.store-selection')).to_contain_text('Подключён к проекту')
  e.get_by_role('textbox',name='Поиск файлов').fill('ready.mbtiles');e.get_by_role('button',name='ready.mbtiles',exact=False).click()
  expect(e.get_by_text('Растровый архив проверен',exact=False)).to_be_visible()
  p.screenshot(path=str(out/f'{width}-shared-mbtiles.png'))
  e.get_by_role('button',name='Добавить в проект').click();p.wait_for_function("()=>document.body.textContent.includes('Изменения сохранены.')");expect(e.get_by_role('button',name='ready.mbtiles',exact=False)).to_have_attribute('aria-pressed','true');expect(e.get_by_role('textbox',name='Поиск файлов')).to_have_value('ready.mbtiles');expect(e.locator('.store-selection')).to_contain_text('Подключён к проекту')
  assert any(call[0]=='PUT' and any(x.get('path')=='store:data/ready.mbtiles' for x in call[1]['sources']) and any(x.get('source_id')=='ready' for x in call[1]['nodes']) for call in calls),calls
  e=p.get_by_role('region',name='Хранилище файлов')
  e.get_by_role('textbox',name='Поиск файлов').fill('новая карта');e.get_by_role('button',name='новая карта & sample.pbf',exact=False).click()
  e.get_by_role('button',name='Проверить импорт').click();command=e.get_by_label('Команда запуска');command.wait_for()
  from base64 import urlsafe_b64decode
  value=command.input_value();encoded=value.split()[-1];assert value.startswith('python tools/start_renderer.py --example --pbf-store-id ')
  assert urlsafe_b64decode(encoded+'='*((-len(encoded))%4)).decode()=='store:data/новая карта & sample.pbf'
  assert all(x.isalnum() or x in '-_' for x in encoded);assert e.get_by_role('button',name='Копировать команду').is_visible()
  p.screenshot(path=str(out/f'{width}-pbf-command.png'))
  # The copied no-host-Python selection is the identical opaque Store ID.
  fallback=e.get_by_text('Python не запускается? Docker Compose',exact=True);expect(fallback).to_be_visible();fallback.click()
  conf=e.get_by_label('Строка для .env.local');expect(conf).to_be_visible();assert conf.input_value()=='MAP_PBF_STORE_ID='+encoded
  assert e.get_by_role('button',name='Копировать строку').is_visible()
  guide=e.get_by_role('link',name='Инструкция: смена региона через Compose');expect(guide).to_have_attribute('href','https://github.com/uia-zyx/rust-map-studio/blob/main/examples/README.md#store-without-python');expect(guide).to_have_attribute('target','_blank');assert 'noopener' in guide.get_attribute('rel')
  assert p.evaluate('document.documentElement.scrollWidth <= innerWidth+1');p.screenshot(path=str(out/f'{width}-pbf-compose-fallback.png'));fallback.click()

  e.get_by_role('textbox',name='Поиск файлов').fill('world.osm.pbf');e.get_by_role('button',name='world.osm.pbf',exact=False).click()
  assert e.get_by_role('button',name='Добавить в проект').is_disabled()
  p.screenshot(path=str(out/f'{width}-raw-pbf.png'))
  e.get_by_role('button',name='Проверить импорт').click();e.get_by_text('Совпадает с активным импортом').wait_for()
  assert e.get_by_text('Файл входит в объединённую базу.',exact=False).is_visible()
  p.screenshot(path=str(out/f'{width}-prepared-pbf.png'))
  e.get_by_role('button',name='Добавить импортированные слои').click();p.wait_for_function("()=>document.body.textContent.includes('Изменения сохранены.')")
  assert any(call[0]=='PUT' and any(x.get('kind')=='catalog' and x.get('table_id')=='roads' for x in call[1]['sources']) for call in calls),calls
  e=p.get_by_role('region',name='Хранилище файлов');expect(e.get_by_role('textbox',name='Поиск файлов')).to_have_value('world.osm.pbf');e.get_by_role('navigation',name='Путь к папке').get_by_role('button',name='store',exact=True).click();e.get_by_role('button',name='raster',exact=False).click();e.get_by_role('button',name='terrain.tif',exact=False).click();e.get_by_role('button',name='Использовать как рельеф').click()
  assert e.get_by_role('button',name='Назначить рельеф',exact=True).is_disabled()
  e.get_by_label('Тип модели высот').select_option('dtm');e.get_by_label('Высоты указаны в метрах').check();assert e.get_by_label('Добавить отмывку рельефа на 2D карту').is_checked()
  p.screenshot(path=str(out/f'{width}-terrain.png'))
  e.get_by_role('button',name='Назначить рельеф',exact=True).click();e.get_by_text('Рельеф 3D',exact=True).wait_for()
  assert any(call[0]=='PUT' and call[1].get('shared_dem')=={'path':'store:raster/terrain.tif','units':'metres','surface_kind':'dtm','allow_approximate_grounding':False} for call in calls),calls
  assert any(call[0]=='PUT' and any(x.get('elevation',{}).get('path')=='store:raster/terrain.tif' for x in call[1]['sources']) and any(x.get('hillshade') for x in call[1]['nodes']) for call in calls),calls
  e.get_by_role('button',name='Автоматический рельеф').click();e.get_by_text('Рельеф 3D',exact=True).wait_for(state='detached')
  assert any(call[0]=='PUT' and 'shared_dem' in call[1] and call[1]['shared_dem'] is None and any(x.get('elevation',{}).get('path')=='store:raster/terrain.tif' for x in call[1]['sources']) for call in calls),calls
  e.get_by_role('button',name='Файлы проекта').click();e.get_by_role('textbox',name='Поиск файлов').fill('local')
  e.get_by_role('button',name='local.geojson',exact=False).click();expect(e.get_by_role('button',name='Добавить в проект')).to_be_enabled();e.get_by_role('button',name='Добавить в проект').click();p.wait_for_function("()=>document.body.textContent.includes('Изменения сохранены.')");expect(e.get_by_role('button',name='Файлы проекта')).to_have_attribute('aria-pressed','true');expect(e.get_by_role('textbox',name='Поиск файлов')).to_have_value('local');expect(e.locator('.store-selection')).to_contain_text('Подключён к проекту')
  e.locator('input[type=file]').set_input_files({'name':'uploaded.geojson','mimeType':'application/geo+json','buffer':b'{"type":"FeatureCollection","features":[]}'})
  e.get_by_role('button',name='uploaded.geojson',exact=False).wait_for()
  assert any(x==('UPLOAD','uploaded.geojson') for x in calls),calls
  assert any(call[0]=='LIST' and call[3] for call in calls),calls
  assert all(call[4]<=12 for call in calls if call[0]=='LIST'),calls
  e.get_by_role('button',name='uploaded.geojson',exact=False).click()
  assert e.get_by_role('button',name='Добавить в проект').is_enabled()
  p.screenshot(path=str(out/f'{width}-upload.png'))
  p.locator('.data-advanced-workflow summary').first.click();p.get_by_role('combobox',name='Тип источника').wait_for()
  assert overflow(p)['doc']<=1,(width,overflow(p))
  assert len(errors)==0,errors
  print('Explorer PASS',width,flush=True)
  c.close()
 browser.close()
server.shutdown()
