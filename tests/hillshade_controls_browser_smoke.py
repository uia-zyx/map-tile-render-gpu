"""Built React frontend against explicit mocked project APIs. Run with native HTTP regression to verify actual rendering."""
from http.server import ThreadingHTTPServer,SimpleHTTPRequestHandler
from pathlib import Path
from urllib.parse import urlparse
import json,threading,io,os,sys
from PIL import Image
from playwright.sync_api import sync_playwright
ROOT=Path(sys.argv[1] if len(sys.argv)>1 else 'web/dist').resolve()
style={'fill':[.56,.7,.5,.75],'stroke':[.19,.28,.19,1],'point':[.24,.39,.2,1],'width':1.2,'radius':3,'generalize':True}
defaults={'mode':'multidirectional','algorithm':'horn','z_factor':1,'compute_edges':True}
layer={'id':'shade','title':'Отмывка региона','kind':'hillshade','visible':True,'opacity':1,'min_zoom':0,'max_zoom':22,'hillshade':defaults}
active={'title':'Проект','view':{'lon':37.62,'lat':54.19,'zoom':15},'sources':[{'kind':'configured','id':'shade','layer_id':'shade'}],'nodes':[{'kind':'layer','id':'shade','title':'Отмывка региона','source_id':'shade','style':style,'visible':True,'opacity':1,'min_zoom':0,'max_zoom':22}]}
puts=[]
buf=io.BytesIO();Image.new('RGBA',(256,256),(112,112,112,255)).save(buf,format='PNG');png=buf.getvalue()
class Handler(SimpleHTTPRequestHandler):
    def __init__(self,*a,**kw):super().__init__(*a,directory=str(ROOT),**kw)
    def log_message(self,*a):pass
    def json(self,val,status=200):
        b=json.dumps(val,ensure_ascii=False).encode();self.send_response(status);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(b)));self.end_headers();self.wfile.write(b)
    def do_GET(self):
        path=urlparse(self.path).path;base='/api/projects/p'
        if path=='/api/projects':return self.json({'enabled':True,'projects':[{'id':'p','title':active['title']}]})
        if path==base:return self.json({'id':'p','active':active,'applied':True})
        if path==base+'/healthz':return self.json({'status':'ok','backend':'cpu','gpu_available':False,'view':active.get('view'),'style_features':{'labels':True}})
        if path==base+'/layers':return self.json([{**layer,'hillshade':active['nodes'][0].get('hillshade',defaults),'opacity':active['nodes'][0]['opacity']}])
        if path==base+'/available-sources':return self.json({'configured':[layer],'catalog':{'sources':[],'trees':[]}})
        if path==base+'/assets':return self.json({'assets':[]})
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
def open_editor(page,mobile=False):
    page.goto(url)
    if mobile:page.locator('#mobileToggle').click()
    page.get_by_role('button',name='Источники и группы').click(timeout=15000)
    dialog=page.get_by_role('dialog',name='Редактор структуры проекта');dialog.wait_for()
    dialog.get_by_role('button',name='Отмывка региона shade').click()
    dialog.get_by_label('Режим отмывки').wait_for()
    return dialog
with sync_playwright() as pw:
    browser=pw.chromium.launch(executable_path=os.environ.get('MAP_BROWSER_EXECUTABLE'),args=['--no-sandbox','--disable-dev-shm-usage'])
    errors=[]
    ctx=browser.new_context(viewport={'width':1440,'height':900})
    page=ctx.new_page();page.on('pageerror',lambda e: errors.append(str(e)))
    dialog=open_editor(page)
    assert not dialog.get_by_label('Азимут света, °').count()
    dialog.get_by_label('Режим отмывки').select_option('regular')
    dialog.get_by_label('Азимут света, °').fill('120')
    dialog.get_by_label('Высота солнца, °').fill('35')
    dialog.get_by_label('Усиление высот').fill('1.5')
    dialog.get_by_label('Режим отмывки').select_option('igor')
    assert not dialog.get_by_label('Высота солнца, °').count()
    dialog.get_by_label('Режим отмывки').select_option('combined')
    dialog.get_by_label('Высота солнца, °').fill('35')
    dialog.get_by_label('Масштаб единиц').select_option('manual')
    dialog.get_by_label('Отношение вертикальных и горизонтальных единиц').fill('1.2')
    dialog.get_by_label('Непрозрачность композиции').fill('0.4')
    dialog.get_by_role('button',name='Активировать изменения').click();dialog.wait_for(state='detached')
    actual=puts[-1]['nodes'][0]
    assert actual['hillshade']=={'mode':'combined','algorithm':'horn','z_factor':1.5,'compute_edges':True,'azimuth':120,'altitude':35,'scale':1.2},actual
    assert actual['opacity']==.4
    dialog=open_editor(page);assert dialog.get_by_label('Высота солнца, °').input_value()=='35'
    dialog.get_by_role('button',name='Отмена',exact=True).click();ctx.close()
    ctx=browser.new_context(viewport={'width':390,'height':844},is_mobile=True,has_touch=True)
    page=ctx.new_page();page.on('pageerror',lambda e:errors.append(str(e)));dialog=open_editor(page,True)
    box=dialog.bounding_box();assert box and box['x']>=0 and box['x']+box['width']<=391 and box['height']<=844,box
    assert page.evaluate('document.documentElement.scrollWidth===innerWidth')
    assert dialog.get_by_label('Режим отмывки').input_value()=='combined'
    dialog.get_by_role('button',name='Восстановить настройки источника').click()
    assert dialog.get_by_label('Режим отмывки').input_value()=='multidirectional'
    dialog.get_by_role('button',name='Отмена',exact=True).click()
    assert len(puts)==1 and not errors,errors
    ctx.close();browser.close()
server.shutdown()
print('PASS: desktop/mobile hillshade form, conditional mode options, activation, saved values, source reset without save')
