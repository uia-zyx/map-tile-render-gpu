"""Actual production React+Chromium UI contract using explicit synthetic HTTP fixture.
Does not certify native PostGIS, DEM, exports or hardware rendering. Hosted
workspace/browser integration tests separately exercise actual native APIs.
Run: npm run build --prefix web; CHROME_BINARY=... python web/tests/ui_audit_browser.py
"""
from playwright.sync_api import sync_playwright
from PIL import Image,ImageDraw
from io import BytesIO
from pathlib import Path
from http.server import SimpleHTTPRequestHandler,ThreadingHTTPServer
from urllib.parse import urlparse
from threading import Thread
import json,os,copy
dist=Path(__file__).resolve().parents[1]/'dist'
class Static(SimpleHTTPRequestHandler):
 def __init__(self,*a,**kw):super().__init__(*a,directory=str(dist),**kw)
 def do_GET(self):
  if urlparse(self.path).path in ('/studio','/'):self.path='/index.html'
  return super().do_GET()
 def log_message(self,*a):pass
server=ThreadingHTTPServer(('127.0.0.1',0),Static);Thread(target=server.serve_forever,daemon=True).start()
base=f'http://127.0.0.1:{server.server_port}'
out=Path(os.environ.get('MAP_TEST_SCREENSHOTS','/tmp/rustmap-ui-audit'));out.mkdir(parents=True,exist_ok=True)
baseline=os.environ.get('MAP_UI_BASELINE')=='1'
style=dict(fill=[.54,.72,.44,.8],stroke=[.18,.25,.23,1],point=[.38,.22,.11,1],width=1.5,radius=5,generalize=True)
layerdefs=[('land','Земная поверхность','Polygon','postgis'),('roads','Дороги','LineString','postgis'),('places','Населённые пункты','Point','postgis'),('photo','Снимок','Raster','raster')]
layers=[dict(id=id,title=title,kind=kind,geometry_type=typ,style=copy.deepcopy(style) if kind!='raster' else None,min_zoom=0,max_zoom=22,visible=True,opacity=1,source_id='fixture-db',table_id=id,queryable=True,attributes_queryable=True,field_hints=[{'name':'name','types':['String']},{'name':'category','types':['String']}]) for id,title,typ,kind in layerdefs]
sources=[dict(kind='configured',id='source-'+l['id'],layer_id=l['id']) for l in layers]
nodes=[dict(kind='layer',id=l['id'],title=l['title'],source_id='source-'+l['id'],style=copy.deepcopy(style),visible=True,opacity=1,min_zoom=0,max_zoom=22) for l in layers]
project=dict(title='Проверка интерфейса',view={'lon':37.6,'lat':55.75,'zoom':14},sources=sources,nodes=nodes)
tables=[dict(id=id,schema='fixture',table=id,geometry_column='geom') for id,_,_,kind in layerdefs if kind=='postgis']
catalog=dict(sources=[dict(id='fixture-db',title='Тестовая база',tables=tables)],trees=[])
features={k:True for k in ('raster_display','style_expressions','symbol_passes','polygon_fills','linked_styles','project_palettes','labels','curved_labels','dash','casing','symbol','hatch','pattern','point_asset','point_outline','feature_fill','spatial_mask','civil_symbols','shared_overlap','composite_batch','composite_preview','partial_composite','layer_blend','vector_mvt','road_network','line_grade','line_options')}
features.update(max_composite_layers=32,max_shared_layers=32)
health=dict(status='ok',backend='cpu',adapter='CPU fixture',gpu_available=False,view=project['view'],style_features=features,attribution='Synthetic UI fixture — not a surveyed map')
columns=[dict(name='name',pg_type='text',kind='text',nullable=True,operators=['eq','ne','is_null','is_not_null']),dict(name='category',pg_type='text',kind='text',nullable=False,operators=['eq','ne','is_null','is_not_null']),dict(name='height',pg_type='float8',kind='number',nullable=True,operators=['eq','ne','lt','lte','gt','gte','is_null','is_not_null'])]
png=Image.new('RGBA',(256,256),(237,238,216,255));draw=ImageDraw.Draw(png);draw.polygon([(0,30),(180,0),(255,100),(210,155),(80,95),(0,150)],fill=(180,199,151,255));draw.line([(0,220),(190,50),(255,40)],fill=(247,233,200,255),width=10);b=BytesIO();png.save(b,format='PNG');png=b.getvalue()
calls=[]
state=copy.deepcopy(project)
fail_layers=False
fail_projects=False
search_fixture=False
def route(r):
 global state
 q=r.request;u=urlparse(q.url);path=u.path
 if u.netloc!=urlparse(base).netloc:r.abort();return
 prefix='/api/projects/audit';rest=path[len(prefix):] if path.startswith(prefix) else path
 if search_fixture and path=='/search/places/status':r.fulfill(json={'enabled':True,'mode':'public','reason':'ready','providers':{'nominatim':'custom','photon':'public'},'default_provider':'photon'});return
 if search_fixture and path=='/search/places':
  calls.append(('SEARCH',q.post_data_json));r.fulfill(json={'results':[{'name':'Tula fixture','lat':54.2,'lon':37.6,'bbox':None}],'attribution':'© OpenStreetMap contributors'});return
 if path=='/api/projects':
  if fail_projects:r.fulfill(status=503,json={});return
  r.fulfill(json={'enabled':True,'projects':[{'id':'audit','title':project['title']}],'presets':[]});return
 if path==prefix:
  if q.method=='PUT':state=q.post_data_json;calls.append(('PUT',copy.deepcopy(state)))
  r.fulfill(json={'id':'audit','active':state,'applied':True,'revision':'a'*64});return
 if rest=='/healthz':r.fulfill(json=health);return
 if rest=='/layers':
  if fail_layers:r.fulfill(status=503,json={});return
  data=[]
  for l in layers:
   n=next((x for x in state['nodes'] if x['id']==l['id']),None)
   if n:data.append({**l,**{'style':n['style'] if l['kind']!='raster' else None,'title':n['title'],'filter':n.get('filter')}})
  r.fulfill(json=data);return
 if rest=='/available-sources':r.fulfill(json={'configured':layers,'catalog':catalog,'manual_sql':True});return
 if rest=='/assets':r.fulfill(json={'assets':[]});return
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
 browser=pw.chromium.launch(executable_path=os.environ.get('CHROME_BINARY','/usr/bin/chromium'),args=['--no-sandbox','--disable-dev-shm-usage'])
 for width,height,lang,theme in [(1440,900,'ru','dark'),(1024,700,'en','light'),(390,844,'ru','dark'),(320,640,'en','light'),(768,430,'en','dark')]:
  state=copy.deepcopy(project);calls.clear()
  c=browser.new_context(viewport={'width':width,'height':height},color_scheme=theme);c.route('**/*',route);p=c.new_page();errors=[];p.on('pageerror',lambda e:errors.append(str(e)))
  p.goto(f'{base}/studio?project=audit&lang={lang}');p.locator('#health[data-status=ok]').wait_for(state='attached',timeout=90000);p.locator('.selected-title h2').wait_for(state='attached');p.wait_for_timeout(250)
  # Default software-WebGL mode must preserve the native Studio experience;
  # the separate forced library case below verifies real upstream components.
  if not baseline:assert p.locator('[data-glass-host]>canvas').count()==0
  if width<851 and not baseline:assert p.locator('[data-glass-host]>canvas').count()==0
  print('map',width,height,lang,overflow(p),flush=True)
  p.screenshot(path=str(out/f'{width}-map.png'))
  if not baseline:
   assert max(overflow(p).values())<=1,(width,overflow(p))
   assert p.evaluate("()=>[...document.querySelectorAll('.topbar .docs-link,.topbar .project-ai-launch')].every(b=>{const r=b.getBoundingClientRect();return [...b.querySelectorAll('span')].filter(s=>s.getClientRects().length&&getComputedStyle(s).display!=='none').every(s=>{const a=s.getBoundingClientRect();return a.left>=r.left-1&&a.right<=r.right+1})})"),'toolbar label outside its own pill'
   # A pane can be narrow even on desktop with both docks open. The output
   # switch must never obscure the camera status.
   assert p.evaluate("""()=>{const a=document.querySelector('.map-output-switch')?.getBoundingClientRect(),b=document.querySelector('.map-top .map-chip')?.getBoundingClientRect();return !a||!b||a.right<=b.left||b.right<=a.left||a.bottom<=b.top||b.bottom<=a.top}"""), 'output switch overlaps camera status'
   if width==1440:
    zoom_in=p.locator('[data-tool-help="zoom-in"]'); zoom_before=p.locator('#zoomLabel').inner_text(); region_before=p.locator('#map').bounding_box()
    zoom_in.hover(); tooltip=p.locator('#studio-contextual-tool-help'); tooltip.wait_for()
    assert tooltip.locator('figure').count()==2 and 'Приблизить' in tooltip.inner_text()
    assert zoom_in.get_attribute('aria-describedby')=='studio-contextual-tool-help'
    assert p.locator('#map').bounding_box()==region_before and p.locator('#zoomLabel').inner_text()==zoom_before
    p.screenshot(path=str(out/'1440-visual-tool-help.png'))
    tooltip.hover();p.wait_for_timeout(350);assert tooltip.is_visible()
    p.keyboard.press('Escape');tooltip.wait_for(state='detached');assert zoom_in.get_attribute('aria-describedby') is None
    # Keyboard focus opens the same accessible overlay; Escape leaves focus in place.
    p.mouse.move(900,600);p.keyboard.press('Tab');zoom_in.focus();tooltip.wait_for();p.keyboard.press('Escape');tooltip.wait_for(state='detached')
   if width<851:
    assert p.evaluate("()=>{const toolbar=document.querySelector('.map-mobile-bottom').getBoundingClientRect();return ['.map-attribution','.ol-scale-line','.map-coords'].every(sel=>{const el=document.querySelector(sel);if(!el)return true;const r=el.getBoundingClientRect();return r.bottom<=toolbar.top+1||r.top>=toolbar.bottom-1})}"),'mobile toolbar obscures map attribution/scale'
  if width<851 and not baseline:
   p.get_by_role('button',name='Поиск места' if lang=='ru' else 'Find a place').click();p.locator('.place-search').wait_for()
   assert p.evaluate("(()=>{const p=document.querySelector('.place-search').getBoundingClientRect();const others=[document.querySelector('.drawing-tools'),document.querySelector('.map-top'),...document.querySelectorAll('.map-controls > .tool-stack')].filter(Boolean).map(e=>e.getBoundingClientRect());return others.every(b=>p.right<=b.left||b.right<=p.left||p.bottom<=b.top||b.bottom<=p.top)})()"), 'search panel overlaps map/drawing tools'
   p.get_by_role('button',name='Закрыть поиск' if lang=='ru' else 'Close search').click()
  if width<851:p.locator('#mobileToggle').click()
  p.locator('[data-node-id="places"] .layer-name').click()
  p.locator('.style-editor').wait_for();p.screenshot(path=str(out/f'{width}-point-editor.png'))
  if not baseline:
   assert p.locator('.style-editor .block-heading').filter(has_text='Точки' if lang=='ru' else 'Points').count()==1
   assert not p.locator('.style-editor .block-heading').filter(has_text='Полигоны' if lang=='ru' else 'Polygons').count()
   if width==1440:
    style_control=p.locator('.style-editor [data-tool-help="paint-color"]').first;style_control.wait_for();before_color=style_control.input_value();style_control.hover();tip=p.locator('#studio-contextual-tool-help');tip.wait_for();assert 'Цвет оформления' in tip.inner_text() and style_control.input_value()==before_color;p.screenshot(path=str(out/'1440-style-tool-help.png'));p.keyboard.press('Escape');tip.wait_for(state='detached')
  if not baseline and width==1440:
   # Different geometry types show only their actual paint controls, while
   # attribute/drawing and implementation-dependent controls stay available.
   for layer,heading,excluded in [('land','Полигоны','Точки'),('roads','Линии и границы','Полигоны')]:
    p.locator(f'[data-node-id="{layer}"] .layer-name').click()
    p.locator('.style-editor .block-heading').filter(has_text=heading).wait_for()
    assert p.locator('.style-editor .block-heading').filter(has_text=excluded).count()==0
   p.locator('[data-node-id="photo"] .layer-name').click()
   p.get_by_text('Параметры снимка или рельефа — в свойствах слоя.').wait_for()
   assert p.get_by_role('button',name='Фильтр данных').count()==0
   p.locator('[data-node-id="places"] .layer-name').click()
   p.get_by_role('button',name='Галерея шаблонов').click()
   gallery=p.locator('dialog.style-template-modal[open]');gallery.wait_for()
   gallery.get_by_label('Поиск шаблонов').fill('zz-unmatched')
   gallery.get_by_role('button',name='Закрыть',exact=True).click()
   p.get_by_role('button',name='Гид и документация').click()
   g=p.locator('dialog.studio-guide[open]');g.wait_for()
   g.get_by_label('Поиск по гиду').fill('GeoJSON')
   g.get_by_role('button',name='Закрыть гид').click()
   p.get_by_role('button',name='Условные знаки').click()
   p.locator('dialog.map-tool-dialog[open]').wait_for()
   p.get_by_role('button',name='Закрыть инструмент карты').click()
   p.get_by_role('button',name='Рельеф карты').click()
   p.locator('dialog.map-tool-dialog[open]').wait_for()
   p.get_by_role('button',name='Закрыть инструмент карты').click()
   p.get_by_role('button',name='Объекты карты',exact=True).click()
   p.locator('.object-inspector').wait_for()
   p.get_by_role('button',name='Закрыть объекты карты').click()
   # Actual query input, visual->manual conversion, before/after cancellation,
   # and exact typed payload passing through the frontend HTTP entrypoint.
   p.get_by_role('button',name='Фильтр данных').click()
   dialog=p.locator('dialog.focused-node-modal[open]')
   dialog.get_by_label('Атрибут фильтра',exact=True).select_option('name')
   dialog.get_by_label('Значение фильтра',exact=True).fill('Fixture')
   assert dialog.get_by_text('Изменения условий не применены.').is_visible()
   p.once('dialog',lambda msg:msg.dismiss())
   dialog.get_by_role('button',name='Закрыть',exact=True).click()
   assert dialog.is_visible() and dialog.get_by_label('Значение фильтра',exact=True).input_value()=='Fixture'
   dialog.get_by_role('button',name='SQL-WHERE вручную',exact=True).click()
   assert 'Fixture' in dialog.get_by_label('SQL-WHERE вручную',exact=True).input_value()
   dialog.get_by_role('button',name='Проверить SQL-WHERE').click()
   dialog.get_by_text('Проверено. Исходный SQL не выполнялся.').wait_for()
   dialog.get_by_role('button',name='Применить фильтр к карте').click()
   dialog.wait_for(state='detached')
   expected=next(n for n in state['nodes'] if n['id']=='places')
   assert expected['filter']=={'op':'eq','column':'name','value':'Fixture'}
   # Explicitly discarded invalid visual input must not return after switching
   # back from manual SQL. Cancelling the confirmation keeps the invalid draft.
   p.get_by_role('button',name='Фильтр данных').click()
   dialog=p.locator('dialog.focused-node-modal[open]')
   dialog.get_by_label('Атрибут фильтра',exact=True).select_option('height')
   dialog.get_by_text('Введите корректное число.').wait_for()
   p.once('dialog',lambda msg:msg.dismiss())
   dialog.get_by_role('button',name='SQL-WHERE вручную',exact=True).click()
   assert dialog.get_by_label('Атрибут фильтра',exact=True).input_value()=='height'
   assert dialog.get_by_text('Введите корректное число.').is_visible()
   p.once('dialog',lambda msg:msg.accept())
   dialog.get_by_role('button',name='SQL-WHERE вручную',exact=True).click()
   assert 'Fixture' in dialog.get_by_label('SQL-WHERE вручную',exact=True).input_value()
   dialog.get_by_role('button',name='Конструктор',exact=True).click()
   assert dialog.get_by_label('Атрибут фильтра',exact=True).input_value()=='name'
   assert dialog.get_by_label('Значение фильтра',exact=True).input_value()=='Fixture'
   assert not dialog.get_by_text('Изменения условий не применены.').count()
   dialog.get_by_role('button',name='Закрыть',exact=True).click()
   dialog.wait_for(state='detached')
   p.locator('.style-editor').wait_for()
   p.get_by_role('button',name='Фильтр отображения').click()
   display=p.locator('dialog.feature-filter-dialog[open]')
   assert display.get_by_role('button',name='Удалить фильтр').is_disabled()
   display.get_by_label('Поле выражения',exact=True).select_option('name')
   display.get_by_label('Значение условия 1',exact=True).fill('Fixture')
   display.get_by_role('button',name='Готово').click()
   display.wait_for(state='detached')
   p.get_by_text('Подписи объектов',exact=True).click()
   p.get_by_role('checkbox',name='Показывать подписи').check()
   # Number editing must allow an intermediate below-minimum digit.
   size=p.locator('.style-editor label.field').filter(has_text='Размер, px').locator('input[type=number]').first
   if size.count()==0:size=p.locator('.style-editor label.field').filter(has_text='Размер подписи').locator('input[type=number]').first
   size.fill('');size.press_sequentially('12');assert size.input_value()=='12';size.press('Tab')
   p.screenshot(path=str(out/'1440-display-filter-labels.png'))
   p.get_by_role('button',name='Применить',exact=True).click()
   p.wait_for_timeout(400)
   assert any('feature_filter' in json.dumps(v) and 'Fixture' in json.dumps(v) for kind,v in calls if kind=='PNG'),calls[-3:]
   # A failed refresh must keep the actual visible accepted layer list.
   fail_layers=True
   p.once('dialog',lambda msg:msg.accept())
   p.get_by_role('button',name='Обновить каталог').click()
   p.get_by_text('Не удалось обновить каталог. Последние известные слои сохранены.').wait_for()
   assert p.locator('[data-node-id="places"] .layer-name').is_visible()
   fail_layers=False
   p.once('dialog',lambda msg:msg.accept())
   p.get_by_role('button',name='Обновить каталог').click()
   p.wait_for_timeout(250)
  if width<851:p.get_by_role('button',name='Закрыть инспектор' if lang=='ru' else 'Close inspector').click()
  p.locator('.workspace-nav>button').nth(0).click();p.locator('.project-picker').wait_for()
  p.screenshot(path=str(out/f'{width}-data.png'));print('data',width,overflow(p),flush=True)
  if not baseline and width==1440:
   p.get_by_role('button',name='Создать проект').click()
   p.get_by_label('Название проекта',exact=True).fill('Город Ёлка')
   assert p.get_by_label('Идентификатор проекта',exact=True).input_value()=='gorod-yolka'
   p.get_by_label('Идентификатор проекта',exact=True).fill('audit')
   assert p.get_by_role('button',name='Создать и открыть').is_disabled()
   p.get_by_role('button',name='Создать проект').click()

  if not baseline:assert max(overflow(p).values())<=1,(width,overflow(p))
  p.locator('.workspace-nav>button').nth(3).click();p.locator('.export-pane').wait_for()
  assert p.locator('#export-sheet-panel').is_visible();p.locator('#viewRegion').click()
  assert p.locator('#export-technical-panel').count()==0;p.screenshot(path=str(out/f'{width}-export.png'));print('export',width,overflow(p),flush=True)
  if not baseline:assert max(overflow(p).values())<=1,(width,overflow(p))
  assert not errors,errors;c.close()
 if not baseline:
  # A real touch context provides non-destructive contextual help. Switching
  # help mode off restores normal one-tap operation.
  state=copy.deepcopy(project);calls.clear()
  c=browser.new_context(viewport={'width':390,'height':844},has_touch=True,is_mobile=True,device_scale_factor=2);c.route('**/*',route);p=c.new_page();p.goto(f'{base}/studio?project=audit&lang=ru');p.locator('#health[data-status=ok]').wait_for(state='attached',timeout=90000)
  z=p.locator('#zoomLabel').inner_text();p.locator('[data-help-toggle]').tap();p.locator('[data-tool-help="zoom-in"]').tap();tooltip=p.locator('#studio-contextual-tool-help');tooltip.wait_for();assert p.locator('#zoomLabel').inner_text()==z
  rect=tooltip.bounding_box();assert rect['x']>=0 and rect['x']+rect['width']<=390 and rect['y']>=0 and rect['y']+rect['height']<=844
  p.screenshot(path=str(out/'390-touch-tool-help.png'));p.locator('[data-help-toggle]').tap();tooltip.wait_for(state='detached');p.locator('[data-tool-help="zoom-in"]').tap();p.wait_for_function("(z)=>document.querySelector('#zoomLabel').textContent!==z",arg=z);c.close()
  # Glass is opt-out and honours accessibility preferences without losing controls.
  for query,options in [('glass=off',{}),('',{'reduced_motion':'reduce'})]:
   state=copy.deepcopy(project);c=browser.new_context(viewport={'width':1024,'height':700},**options);c.route('**/*',route);p=c.new_page();p.goto(f'{base}/studio?project=audit&lang=ru&{query}');p.locator('#health[data-status=ok]').wait_for(state='attached',timeout=90000);assert p.locator('[data-glass-host]>canvas').count()==0;p.locator('.workspace-nav>button').nth(1).click();p.locator('.sources-workspace').wait_for();c.close()
  # Exercise the original full-kit SDK controls with WebGL deliberately disabled
  # in a bounded Settings browser. This tests the library’s own real fallback
  # rather than making an operator-interaction test depend on software shader
  # timing. Ordinary app tests cover the automatic low-cost runtime fallback.
  state=copy.deepcopy(project);kit_browser=pw.chromium.launch(executable_path=os.environ.get('CHROME_BINARY','/usr/bin/chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--disable-webgl','--disable-webgl2']);c=kit_browser.new_context(viewport={'width':1440,'height':900},color_scheme='light');c.route('**/*',route);p=c.new_page();p.goto(f'{base}/studio?project=audit&lang=ru&workspace=settings&glass=on');p.locator('#health[data-status=ok]').wait_for(state='attached',timeout=120000);store_select=p.locator('.studio-liquid-select').filter(has_text='Тип хранилища');cache_select=p.locator('.studio-liquid-select').filter(has_text='Кеширование карты');store_select.wait_for(state='attached',timeout=120000);source_details=p.locator('details.settings-configured');source_details.locator('summary').click();store_select.wait_for(timeout=90000);store_select.get_by_role('combobox').click(timeout=90000);p.get_by_role('option',name='PostGIS',exact=True).click(timeout=90000);p.locator('.settings-configured-list .structure-row').last.wait_for();assert p.locator('.settings-configured-list .structure-row').count()==3;source_details.locator('summary').click();cache_select.wait_for(timeout=120000);p.locator('.studio-liquid-button[data-glass-host]').first.wait_for(timeout=120000)
  assert p.locator('.studio-liquid-card[data-glass-host]').count()>0 and p.locator('.studio-liquid-select .studio-liquid-select-trigger[role=combobox]').count()>0
  assert p.locator('.studio-liquid-button[data-glass-host]>canvas').count()>0
  p.screenshot(path=str(out/'1440-liquid-full-kit-settings.png'));print('LIQUID_GLASS_FULL_KIT_MOUNTED',p.locator('.studio-liquid-button[data-glass-host]').count(),'GPU_RASTER_READY',p.locator('[data-glass-ready]').count(),flush=True)
  # The real SDK select and menu open/close without modifying the project. Software
  # WebGL may use the original kit CSS fallback while its GPU shaders compile.
  selector=cache_select.get_by_role('combobox')
  # Tab into the existing SDK trigger, then assert one keyboard outline (no
  # duplicated utility ring/canvas rim). Escape must not change its selection.
  selector.focus();p.keyboard.press('Tab');p.keyboard.press('Shift+Tab')
  assert selector.evaluate("e=>document.activeElement===e&&e.matches(':focus-visible')")
  assert selector.evaluate("e=>getComputedStyle(e).outlineStyle==='solid'&&getComputedStyle(e).outlineWidth==='2px'&&getComputedStyle(e).boxShadow==='none'")
  before=selector.inner_text();selector.press('Enter')
  popup=p.locator('.studio-liquid-select-popup:visible');popup.wait_for(timeout=90000)
  p.get_by_role('option',name='Прямой SQL · без кеша').wait_for(timeout=90000)
  assert popup.locator('canvas').count()==0
  assert popup.evaluate("e=>{const c=getComputedStyle(e),ref=getComputedStyle(document.documentElement).getPropertyValue('--panel').trim();const probe=document.createElement('span');probe.style.backgroundColor=ref;document.body.append(probe);const expected=getComputedStyle(probe).backgroundColor;probe.remove();return c.backgroundColor===expected&&c.opacity==='1'&&!c.backgroundColor.includes('rgba')}")
  assert popup.bounding_box()['width']>=min(selector.bounding_box()['width'],576,p.viewport_size['width']-24)-1
  p.screenshot(path=str(out/'1440-liquid-opaque-select.png'))
  p.keyboard.press('Escape');popup.wait_for(state='hidden');assert selector.inner_text()==before
  p.locator('.studio-liquid-action-trigger').wait_for(timeout=90000);p.locator('.studio-liquid-action-trigger').click(timeout=90000);p.get_by_role('menuitem',name='Топография').wait_for(timeout=90000);p.keyboard.press('Escape')
  # Scroll the actual selected layer, not a document/page or map: expanded
  # controls must remain reachable and sticky action footer inside the dock.
  p.locator('.workspace-nav>button').nth(2).click();p.locator('[data-node-id="places"] .layer-name').click()
  panel=p.locator('#studio-dock-right .inspector-scroll');panel.wait_for(state='visible')
  p.set_viewport_size({'width':1440,'height':520})
  for name in ('Упрощение и масштаб','Подписи объектов'):
   summary=panel.locator('summary').filter(has_text=name).first
   if not summary.evaluate("e=>e.parentElement.open"):summary.click()
  panel.evaluate('e=>e.scrollTop=0')
  assert panel.evaluate("e=>e.scrollHeight>e.clientHeight+30"),'expanded inspector did not produce bounded scrolling'
  before_map=p.locator('.map-main').bounding_box();before_doc=p.evaluate('window.scrollY')
  panel.hover(position={'x':10,'y':20});p.mouse.wheel(0,400)
  p.wait_for_function("()=>document.querySelector('#studio-dock-right .inspector-scroll').scrollTop>0")
  assert p.evaluate('window.scrollY')==before_doc and p.locator('.map-main').bounding_box()==before_map
  panel.evaluate('e=>e.scrollTop=e.scrollHeight')
  assert panel.evaluate("e=>{const footer=e.querySelector('.editor-actions'),a=e.getBoundingClientRect(),b=footer.getBoundingClientRect();return b.top>=a.top-1&&b.bottom<=a.bottom+2}"),'layer action buttons clipped below viewport'
  p.screenshot(path=str(out/'1440-liquid-inspector-scroll.png'))
  # Whole-row help for the real point inspector: hover never edits style and
  # keyboard focus on a nested control receives its actual accessible description.
  p.set_viewport_size({'width':1440,'height':900})
  tip=p.locator('#studio-contextual-tool-help')
  def check_help(id,name,control=None):
   row=panel.locator('[data-tool-help="'+id+'"]').first
   row.scroll_into_view_if_needed();row.hover()
   if id=='outline-width':
    # Reproduce delayed browser scroll notification after pointerover.
    # This visible row must still own the pointer above the sticky footer.
    assert row.evaluate("e=>{const r=e.getBoundingClientRect();return e.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))}"),'row obscured by sticky footer'
    panel.evaluate("e=>e.dispatchEvent(new Event('scroll'))")
   tip.wait_for(timeout=10000)
   assert name in tip.locator('.tool-help-title').inner_text() and tip.locator('figure').count()==2
   if control:assert card_desc(control),id
   p.keyboard.press('Escape');tip.wait_for(state='detached')
  def card_desc(control):
   return 'studio-contextual-tool-help' in (control.get_attribute('aria-describedby') or '').split()
  auto=panel.get_by_role('checkbox',name='Автоматический символ по классу')
  initially=auto.is_checked()
  check_help('class-symbols','Автоматический символ по классу',auto);assert auto.is_checked()==initially
  if not initially:auto.check()
  for id,name in [('compact-signs','Лаконичные геометрические знаки'),('monochrome-symbols','Монохромные символы'),('fallback-symbol','Резервный знак по классу объекта')]:
   control=panel.get_by_role('checkbox',name=name,exact=True);before=control.is_checked();check_help(id,name,control);assert control.is_checked()==before
  focus=panel.get_by_role('checkbox',name='Монохромные символы',exact=True)
  focus.scroll_into_view_if_needed();p.mouse.move(900,480);focus.focus();p.keyboard.press('Tab');p.keyboard.press('Shift+Tab')
  tip.wait_for(timeout=10000);assert 'Монохромные символы' in tip.locator('.tool-help-title').inner_text() and card_desc(focus)
  p.screenshot(path=str(out/'1440-point-symbol-keyboard-help.png'));p.keyboard.press('Escape');tip.wait_for(state='detached');assert not card_desc(focus)
  outline=panel.get_by_role('checkbox',name='Контур вокруг знака')
  check_help('point-outline','Обводка значков',outline)
  if not outline.is_checked():outline.check()
  check_help('outline-width','Ширина обводки знака')
  compact=panel.get_by_role('checkbox',name='Лаконичные геометрические знаки')
  if not compact.is_checked():compact.check()
  fallback=panel.get_by_role('checkbox',name='Резервный знак по классу объекта')
  assert fallback.is_disabled();check_help('fallback-symbol','Резервный знак по классу объекта',fallback)
  # This context is discarded; no style is applied or saved.
  c.close();kit_browser.close()
  # History navigation cannot bypass the unsaved style confirmation.
  state=copy.deepcopy(project);c=browser.new_context(viewport={'width':1440,'height':900});c.route('**/*',route);p=c.new_page();p.goto(f'{base}/studio?project=audit&lang=ru');p.locator('#health[data-status=ok]').wait_for(state='attached',timeout=90000);p.locator('.workspace-nav>button').nth(1).click();p.locator('.sources-workspace').wait_for();p.locator('.workspace-nav>button').nth(2).click();p.locator('[data-node-id="places"] .layer-name').click();p.locator('.style-editor').wait_for()
  p.get_by_text('Подписи объектов',exact=True).click();p.get_by_role('checkbox',name='Показывать подписи').check();p.get_by_text('Черновик',exact=True).wait_for();p.locator('.studio-project-title').get_by_text('Не сохранено',exact=True).wait_for();deny=[]
  def reject_history(dialog):deny.append(dialog.message);dialog.dismiss()
  p.once('dialog',reject_history);p.evaluate('history.back()');p.wait_for_function("()=>!new URLSearchParams(location.search).has('workspace')");p.wait_for_timeout(200);assert deny and p.get_by_text('Черновик',exact=True).is_visible() and p.get_by_role('checkbox',name='Показывать подписи').is_checked()
  p.once('dialog',lambda msg:msg.accept());p.evaluate('history.back()');p.locator('.sources-workspace').wait_for();c.close()
  # Both API choices remain explicit, with no request on typing, switching
  # providers or opening the map. All responses are synthetic test fixtures.
  search_fixture=True;state=copy.deepcopy(project);calls.clear()
  c=browser.new_context(viewport={'width':1440,'height':900});c.route('**/*',route);p=c.new_page();p.goto(f'{base}/studio?project=audit&lang=en&workspace=settings&glass=off');p.locator('#health[data-status=ok]').wait_for(state='attached',timeout=90000)
  p.locator('summary').filter(has_text='Address and place search').first.click()
  p.get_by_label('Search provider',exact=True).select_option('nominatim')
  assert not p.locator('.search-provider-info-body').is_visible()
  p.locator('.search-provider-info>summary').click();assert p.locator('.search-provider-info-body').is_visible();p.locator('.search-provider-info>summary').click()
  assert not any(k=='SEARCH' for k,v in calls)
  p.get_by_label('Search provider',exact=True).scroll_into_view_if_needed();p.screenshot(path=str(out/'1440-search-settings.png'))
  p.locator('.workspace-nav>button').nth(2).click()
  p.get_by_role('button',name='Find a place').click()
  p.get_by_label('Search provider',exact=True).wait_for()
  assert p.evaluate("()=>{const a=document.querySelector('.place-search').getBoundingClientRect(),b=document.querySelector('.map-output-switch').getBoundingClientRect();return a.right<=b.left||b.right<=a.left||a.bottom<=b.top||b.bottom<=a.top}"),'search must not overlap PNG/PBF selector'
  assert p.get_by_label('Search provider',exact=True).input_value()=='nominatim'
  p.locator('.place-search input').fill('Tula')
  assert not any(k=='SEARCH' for k,v in calls)
  p.get_by_label('Search provider',exact=True).select_option('photon')
  assert not p.locator('.search-provider-info-body').is_visible()
  assert not any(k=='SEARCH' for k,v in calls)
  p.locator('.place-search-submit').click();p.get_by_text('Tula fixture',exact=True).wait_for()
  assert [v for k,v in calls if k=='SEARCH']==[{'query':'Tula','language':'en','provider':'photon'}]
  p.screenshot(path=str(out/'1440-photon-search.png'));c.close()
  search_fixture=False
 browser.close()
server.shutdown()
print('UI fixture actual Chromium complete')


