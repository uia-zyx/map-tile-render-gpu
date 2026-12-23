"""Actual built React frontend against explicit mocked project APIs, no live database."""
from http.server import ThreadingHTTPServer,SimpleHTTPRequestHandler
from pathlib import Path
from urllib.parse import urlparse
import json,threading,io,os,sys
from PIL import Image
from playwright.sync_api import sync_playwright
ROOT=Path(sys.argv[1] if len(sys.argv)>1 else 'web/dist').resolve()
assert (ROOT/'index.html').is_file(), 'Run npm run build --prefix web first'
style={'fill':[.56,.7,.5,.75],'stroke':[.19,.28,.19,1],'point':[.24,.39,.2,1],'width':1.2,'radius':3,'generalize':True}
active={'title':'Проект','view':{'lon':0,'lat':0,'zoom':0},'sources':[],'nodes':[]}
requests=[];puts=[]
buf=io.BytesIO();Image.new('RGBA',(256,256),(30,70,100,255)).save(buf,format='PNG');png=buf.getvalue()
def flatten(ns):
    for n in ns:
        if n['kind']=='group': yield from flatten(n['children'])
        else: yield {'id':n['id'],'title':n['title'],'kind':'postgis' if n['source_id']=='roads-src' else 'geojson','visible':n['visible'],'opacity':n['opacity'],'min_zoom':n['min_zoom'],'max_zoom':n['max_zoom'],'style':n['style']}
class Handler(SimpleHTTPRequestHandler):
    def __init__(self,*a,**kw):super().__init__(*a,directory=str(ROOT),**kw)
    def log_message(self,*a):pass
    def json(self,val,status=200):
        b=json.dumps(val,ensure_ascii=False).encode();self.send_response(status);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(b)));self.end_headers();self.wfile.write(b)
    def do_GET(self):
        path=urlparse(self.path).path;requests.append(path)
        base='/api/projects/p'
        if path=='/api/projects':return self.json({'enabled':True,'projects':[{'id':'p','title':active['title']}]})
        if path==base:return self.json({'id':'p','active':active,'applied':True})
        if path==base+'/healthz':return self.json({'status':'ok','backend':'cpu','gpu_available':False,'view':active.get('view'),'style_features':{'labels':True}})
        if path==base+'/layers':return self.json(list(flatten(active['nodes'])))
        if path==base+'/available-sources':return self.json({'configured':[{'id':'base','title':'Базовый','kind':'geojson','style':style,'min_zoom':0,'max_zoom':22,'opacity':1,'visible':True}],'catalog':{'sources':[{'id':'gis','title':'ГИС','tables':[{'id':'roads','schema':'public','table':'roads','geometry_column':'geom'}]}],'trees':[]}})
        if path==base+'/assets':return self.json({'assets':[{'path':'data/parks.geojson','size_bytes':123}]})
        if path==base+'/catalog/gis/roads':return self.json({'columns':[{'name':'class','kind':'text','operators':['eq','ne']},{'name':'lanes','kind':'integer','operators':['eq','gte']}]})
        if '/tiles/' in path:
            self.send_response(200);self.send_header('Content-Type','image/png');self.send_header('Content-Length',str(len(png)));self.end_headers();self.wfile.write(png);return
        if path.startswith('/api') or path=='/layers':return self.json({'error':'fixture route missing'},404)
        return super().do_GET()
    def do_PUT(self):
        global active
        assert urlparse(self.path).path=='/api/projects/p'
        active=json.loads(self.rfile.read(int(self.headers['Content-Length'])));puts.append(active)
        self.json({'id':'p','active':active,'applied':True})
server=ThreadingHTTPServer(('127.0.0.1',0),Handler)
threading.Thread(target=server.serve_forever,daemon=True).start()
url=f'http://127.0.0.1:{server.server_address[1]}/?project=p'
out=Path(os.environ.get('MAP_BROWSER_SHOTS','/tmp/map-project-editor-shots'));out.mkdir(parents=True,exist_ok=True)
with sync_playwright() as pw:
    browser=pw.chromium.launch(executable_path=os.environ.get('MAP_BROWSER_EXECUTABLE'),args=['--no-sandbox','--disable-dev-shm-usage'])
    ctx=browser.new_context(viewport={'width':1440,'height':900})
    page=ctx.new_page();errors=[];page.on('pageerror',lambda e: errors.append(str(e)))
    page.goto(url);page.get_by_role('button',name='Источники и группы').click(timeout=15000)
    dialog=page.get_by_role('dialog',name='Редактор структуры проекта');dialog.wait_for()
    dialog.get_by_label('Тип источника').select_option('catalog')
    dialog.get_by_label('Разрешённый источник').select_option('gis')
    dialog.get_by_label('Таблица PostGIS').select_option('roads')
    dialog.get_by_label('Алиас источника').fill('roads-src')
    dialog.get_by_role('button',name='Добавить источник',exact=True).click()
    dialog.get_by_label('Тип узла').select_option('group')
    dialog.get_by_label('Идентификатор узла').fill('transport')
    dialog.get_by_label('Название узла',exact=True).fill('Транспорт')
    dialog.get_by_role('button',name='Добавить группу',exact=True).click()
    dialog.get_by_label('Тип узла').select_option('layer')
    dialog.get_by_label('Родительская группа').select_option('transport')
    dialog.get_by_label('Идентификатор узла').fill('major')
    dialog.get_by_label('Название узла',exact=True).fill('Магистрали')
    dialog.get_by_label('Источник слоя').select_option('roads-src')
    dialog.get_by_role('button',name='Добавить слой',exact=True).click()
    dialog.get_by_label('Атрибут фильтра').select_option('class')
    dialog.get_by_label('Оператор фильтра').select_option('eq')
    dialog.get_by_label('Значение фильтра').fill('primary')
    dialog.get_by_role('button',name='Добавить фильтр',exact=True).click()
    dialog.locator('.structure-node').filter(has_text='Транспорт').click()
    dialog.get_by_label('Атрибут фильтра').select_option('lanes')
    dialog.get_by_label('Оператор фильтра').select_option('gte')
    dialog.get_by_label('Значение фильтра').fill('2')
    dialog.get_by_role('button',name='Добавить фильтр',exact=True).click()
    dialog.get_by_label('Тип источника').select_option('asset')
    dialog.get_by_label('Разрешённый источник').select_option('data/parks.geojson')
    dialog.get_by_label('Алиас источника').fill('parks-src')
    dialog.get_by_role('button',name='Добавить источник',exact=True).click()
    dialog.get_by_label('Родительская группа').select_option('')
    dialog.get_by_label('Идентификатор узла').fill('park')
    dialog.get_by_label('Название узла',exact=True).fill('Парки')
    dialog.get_by_label('Источник слоя').select_option('parks-src')
    dialog.get_by_role('button',name='Добавить слой',exact=True).click()
    page.screenshot(path=str(out/'desktop-fixture.png'))
    dialog.get_by_role('button',name='Активировать изменения').click();dialog.wait_for(state='detached')
    page.wait_for_function("document.querySelectorAll('.layer-row').length===2")
    assert len(puts)==1,puts
    assert active['nodes'][0]['filter']=={'op':'gte','column':'lanes','value':2},active
    assert active['nodes'][0]['children'][0]['filter']=={'op':'eq','column':'class','value':'primary'}
    assert active['sources'][1]['path']=='data/parks.geojson'
    assert not errors,errors
    assert '/layers' not in requests and all(p.startswith('/api/projects/p/tiles/') for p in requests if '/tiles/' in p)
    print('DESKTOP project sources, nested group/leaf filters, asset, activation, scoped map: OK',flush=True)
    ctx.close()
    ctx=browser.new_context(viewport={'width':390,'height':844},is_mobile=True,has_touch=True)
    page=ctx.new_page();page.on('pageerror',lambda e:errors.append(str(e)));page.goto(url)
    page.locator('#mobileToggle').click();page.get_by_role('button',name='Источники и группы').click();dialog=page.get_by_role('dialog',name='Редактор структуры проекта')
    box=dialog.bounding_box();assert box and box['x']>=0 and box['x']+box['width']<=391 and box['height']<=844,box
    assert page.evaluate('document.documentElement.scrollWidth===innerWidth')
    page.screenshot(path=str(out/'mobile-fixture.png'))
    dialog.get_by_role('button',name='Отмена',exact=True).click();dialog.wait_for(state='detached')
    assert len(puts)==1 and not errors
    print('MOBILE modal fits, cancel remains read-only, no JS errors: OK',flush=True)
    ctx.close();browser.close()
server.shutdown()
