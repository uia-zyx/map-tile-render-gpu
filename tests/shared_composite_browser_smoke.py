"""Actual built React, mocked bounded server APIs: verifies shared routing, not map pixels."""
from http.server import ThreadingHTTPServer,SimpleHTTPRequestHandler
from pathlib import Path
from urllib.parse import urlparse,parse_qs
import json,threading,io,os,sys,zipfile,time
from PIL import Image
from playwright.sync_api import sync_playwright
ROOT=Path(sys.argv[1] if len(sys.argv)>1 else 'web/dist').resolve()
assert (ROOT/'index.html').is_file()
style={'fill':[.56,.7,.5,.75],'stroke':[.19,.28,.19,1],'point':[.24,.39,.2,1],'width':1.2,'radius':3,'generalize':True}
layers=[{'id':i,'title':title,'kind':'geojson','visible':True,'opacity':1,'min_zoom':0,'max_zoom':22,'style':style} for i,title in [('low','Обычные точки'),('high','Важные точки')]]
active={'title':'Проект','view':{'lon':0,'lat':0,'zoom':0},'sources':[],'nodes':[]}
requests=[];posts=[]
buf=io.BytesIO();Image.new('RGBA',(256,256),(30,70,100,255)).save(buf,format='PNG');png=buf.getvalue()
class Handler(SimpleHTTPRequestHandler):
    def __init__(self,*a,**kw):super().__init__(*a,directory=str(ROOT),**kw)
    def log_message(self,*a):pass
    def reply(self,val,status=200,kind='application/json'):
        raw=json.dumps(val,ensure_ascii=False).encode() if kind=='application/json' else val
        self.send_response(status);self.send_header('Content-Type',kind);self.send_header('Content-Length',str(len(raw)));self.end_headers();self.wfile.write(raw)
    def do_GET(self):
        u=urlparse(self.path);path=u.path;requests.append((path,parse_qs(u.query)))
        base='/api/projects/p'
        if path=='/api/projects':return self.reply({'enabled':True,'projects':[{'id':'p','title':active['title']}]})
        if path==base:return self.reply({'id':'p','active':active,'applied':True})
        if path==base+'/healthz':return self.reply({'status':'ok','backend':'cpu','gpu_available':False,'view':active.get('view'),'style_features':{'labels':True,'shared_overlap':True,'max_shared_layers':32,'composite_preview':True,'max_composite_layers':128}})
        if path==base+'/layers':return self.reply(layers)
        if path==base+'/exports/xyz/capabilities':return self.reply({'format':'zip','max_tiles':4096,'max_layers':16,'max_bytes':536870912,'max_seconds':300,'max_concurrent':1,'partial_manifest':True,'shared_composite':True})
        if '/composite/' in path and parse_qs(u.query).get('priorities')==['0,1']:time.sleep(.8)
        if '/tiles/' in path or '/composite/' in path:
            try:return self.reply(png,kind='image/png')
            except (BrokenPipeError,ConnectionResetError):return
        if path==base+'/wms':return self.reply(png,kind='image/png')
        if path.startswith('/api') or path=='/layers':return self.reply({'error':'fixture route missing'},404)
        return super().do_GET()
    def do_POST(self):
        path=urlparse(self.path).path
        if '/composite/' in path:
            body=json.loads(self.rfile.read(int(self.headers['Content-Length'])).decode());posts.append((path,body))
            try:return self.reply(png,kind='image/png')
            except (BrokenPipeError,ConnectionResetError):return
        if path!='/api/projects/p/exports/xyz/download':return self.reply({'error':'fixture route missing'},404)
        q=parse_qs(self.rfile.read(int(self.headers['Content-Length'])).decode());posts.append((path,json.loads(q['request'][0])))
        b=io.BytesIO()
        with zipfile.ZipFile(b,'w') as archive:archive.writestr('manifest.json','{"complete":true,"fixture":true}')
        self.send_response(200);self.send_header('Content-Type','application/zip');self.send_header('Content-Disposition','attachment; filename="fixture.zip"');self.send_header('Content-Length',str(len(b.getvalue())));self.end_headers();self.wfile.write(b.getvalue())
server=ThreadingHTTPServer(('127.0.0.1',0),Handler)
threading.Thread(target=server.serve_forever,daemon=True).start()
url=f'http://127.0.0.1:{server.server_address[1]}/?project=p'
def is_final_query(path,q):return '/api/projects/p/composite/' in path and q.get('priorities')==['0,10'] and q.get('buffer')==['6']
def settle(p):
    for _ in range(100):
        status=p.locator('#tileStatus').inner_text()
        if 'PNG' in status and 'ошибок' not in status:
            p.wait_for_timeout(350)
            status=p.locator('#tileStatus').inner_text()
            if 'PNG' in status and 'ошибок' not in status:return
        p.wait_for_timeout(200)
    raise AssertionError('Tile accounting did not settle: '+p.locator('#tileStatus').inner_text())
with sync_playwright() as pw:
    browser=pw.chromium.launch(executable_path=os.environ.get('MAP_BROWSER_EXECUTABLE'),args=['--no-sandbox','--disable-dev-shm-usage'])
    for w,h in [(1280,800),(390,844)]:
        start=len(requests)
        p=browser.new_page(viewport={'width':w,'height':h});errors=[];p.on('pageerror',lambda e: errors.append(str(e)))
        p.goto(url);p.wait_for_selector('.shared-overlap',state='attached',timeout=20000)
        if w<600:p.get_by_role('button',name='Слои',exact=True).first.click()
        p.locator('.shared-overlap summary').click();assert p.get_by_label('Режим карты').input_value()=='single'
        p.get_by_text('Единый рендер активен.').wait_for(timeout=15000)
        p.get_by_label('Приоритет Важные точки').fill('10');p.get_by_label('Отступ между объектами, px').fill('6')
        if w<600:p.get_by_role('button',name='Закрыть слои').click()
        for _ in range(80):
            if any(is_final_query(path,q) for path,q in requests[start:]):break
            p.wait_for_timeout(200)
        assert any(is_final_query(path,q) for path,q in requests[start:]),requests[-15:]
        settle(p);final_paths=[path for path,q in requests[start:] if is_final_query(path,q)]
        assert len(final_paths)==len(set(final_paths)),final_paths
        # Changing a local layer opacity cannot silently produce a misleading
        # composed image using stale saved server opacity.
        if w<600:p.get_by_role('button',name='Слои',exact=True).first.click()
        opacity=p.get_by_label('Непрозрачность: Важные точки');before=len(posts);request_before=len(requests);opacity.press('ArrowLeft')
        if w<600:p.get_by_role('button',name='Закрыть слои').click()
        for _ in range(80):
            if any('/composite/' in path and any(l.get('opacity')==.95 for l in body['layers']) for path,body in posts[before:]):break
            p.wait_for_timeout(200)
        assert any('/composite/' in path and any(l.get('opacity')==.95 for l in body['layers']) for path,body in posts[before:]),posts[before:]
        assert not any('/tiles/' in path for path,_ in requests[request_before:])
        if w<600:p.get_by_role('button',name='Слои',exact=True).first.click()
        reentry=len(requests);opacity.press('ArrowRight');p.get_by_text('Единый рендер активен.').wait_for(timeout=10000)
        for _ in range(80):
            if any(is_final_query(path,q) for path,q in requests[reentry:]):break
            p.wait_for_timeout(200)
        assert any(is_final_query(path,q) for path,q in requests[reentry:]),requests[-15:]
        settle(p)
        if w<600:p.get_by_role('button',name='Закрыть слои').click();p.get_by_role('button',name='Экспорт',exact=True).click()
        else:p.get_by_role('tab',name='Экспорт').click()
        p.get_by_role('button',name='Текущий вид').click()
        wms_start=len(requests);p.get_by_role('button',name='Скачать PNG').click()
        p.get_by_text('PNG получен и передан на скачивание.').wait_for(timeout=15000)
        assert any(path.endswith('/api/projects/p/wms') and q.get('DECLUTTER')==['shared'] and q.get('PRIORITIES')==['0,10'] and q.get('BUFFER')==['6'] for path,q in requests[wms_start:]),requests[-15:]
        count=len(posts);p.get_by_role('button',name='Скачать ZIP с PNG').click()
        for _ in range(60):
            if len(posts)>count:break
            p.wait_for_timeout(200)
        assert len(posts)>count,posts
        _,body=posts[-1];assert body['shared_declutter']=={'buffer':6,'priorities':[0,10]} and body['layers']==[{'id':'low'},{'id':'high'}],body
        if w<600:p.get_by_role('button',name='Закрыть инспектор').click();p.get_by_role('button',name='Слои',exact=True).first.click()
        p.get_by_label('Режим карты').select_option('layers')
        refresh_start=len(requests);p.get_by_role('button',name='Обновить каталог').click()
        if w<600:p.get_by_role('button',name='Закрыть слои').click()
        for _ in range(80):
            if any(path.endswith('/layers') for path,_ in requests[refresh_start:]) and any('/tiles/' in path for path,_ in requests[refresh_start:]):break
            p.wait_for_timeout(200)
        assert any('/tiles/' in path for path,_ in requests[refresh_start:]),requests[-15:]
        settle(p);tail_count=len([x for x in requests[refresh_start:] if '/tiles/' in x[0]])
        p.wait_for_timeout(500);assert len([x for x in requests[refresh_start:] if '/tiles/' in x[0]])==tail_count,'unstable repeated tile fetch'
        assert not errors,errors
        assert 'ошибок' not in p.locator('#tileStatus').inner_text()
        assert p.evaluate('document.documentElement.scrollWidth <= innerWidth+1')
        p.close()
    browser.close()
server.shutdown()
print('Built React fixture desktop/mobile shared composite URL with priorities/buffer, WMS query, ZIP body, draft opacity single POST, return to individual tiles and catalog refresh, no overflow/errors')
