"""Actual built React + Rust vector mode smoke; diagnostic polygon over synthetic DEM fixture.
Usage: python tests/mvt_preview_browser_live.py /path/to/bin web/dist output_dir
No mocks for normal rendering. Explicit fault injection tests failure isolation.
"""
import contextlib,io,json,math,os,pathlib,re,shutil,socket,subprocess,sys,tempfile,time
import urllib.error,urllib.request,urllib.parse
from PIL import Image
from playwright.sync_api import sync_playwright
from composite_preview_http_smoke import fixture,ok,coords,shape

binary=pathlib.Path(sys.argv[1]).resolve();dist=pathlib.Path(sys.argv[2]).resolve();out=pathlib.Path(sys.argv[3]).resolve();out.mkdir(parents=True,exist_ok=True)
assert (dist/'index.html').is_file()

def prepare(root):
    fixture(root)
    config=json.loads((root/'config.json').read_text());v=config['layers'][-1];v['title']='MVT polygon';v['style']['fill']=[1,0,1,1]
    v['style']['feature_zoom']={'field':'category','default_range':[0,0],'categories':{'only15':[15,15]}}
    shape=json.loads((root/'vector.geojson').read_text());shape['features'][0]['properties']={'category':'only15','private':'NEVER_CLIENT_ATTRIBUTE'};(root/'vector.geojson').write_text(json.dumps(shape))
    # A separate exact numeric-scale layer must not even request z16 MVT.
    shape_file=root/'scale.geojson'
    ring=[coords(px,py) for px,py in [(178,95),(208,95),(208,125),(178,125),(178,95)]]
    shape_file.write_text(json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','properties':{},'geometry':{'type':'Polygon','coordinates':[ring]}}]}))
    denominator15=(2*20037508.342789244)/(256*2**15*.00028)
    config['layers'].append({'id':'scale','title':'Numeric-scale polygon','kind':'geojson','path':'scale.geojson','min_scale_denominator':denominator15*.75,'max_scale_denominator':denominator15*1.5,'style':{'generalize':False,'fill':[0,1,1,1],'stroke':[0,0,0,0],'width':0,'point':[0,0,0,0],'radius':0}})
    # Second local diagnostic vector is label-dependent and must stay server PNG.
    (root/'advanced.geojson').write_text(json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','properties':{'name':'PNG sign'},'geometry':{'type':'Point','coordinates':coords(80,80)}}]}))
    config['layers'].append({'id':'advanced','title':'Advanced label','kind':'geojson','path':'advanced.geojson','style':{'generalize':False,'label':{'field':'name'},'point':[0,0,0,1],'radius':2}})
    config['layers'].append({'id':'hidden','title':'Hidden','kind':'geojson','path':'vector.geojson','visible':False,'style':{'generalize':False}})
    (root/'config.json').write_text(json.dumps(config))

@contextlib.contextmanager
def server(root):
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') and 'OPENAI' not in k}
    env.update(MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_AI_ENABLE='0',MAP_MVT_ENABLE='1',MAP_CONFIG=str(root/'config.json'),MAP_PROJECTS_DIR=str(root/'projects'),MAP_WEB_DIST=str(dist))
    with (root/'server.log').open('wb') as log:
        proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(150):
                assert proc.poll() is None,(root/'server.log').read_text()
                try:
                    health=json.loads(ok(base,'/healthz')[1]);break
                except OSError:time.sleep(.15)
            else:raise AssertionError('startup timeout')
            assert health['style_features']['vector_mvt'] is True
            ok(base,'/api/projects/mvt-preview','POST',{'title':'MVT preview'})
            yield base
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()

def wait_png(page):
    page.wait_for_function("""()=>{let e=document.querySelector('#tileStatus');return e&&/^PNG · [1-9]/.test(e.innerText)&&!e.innerText.includes('ошибок')}""",timeout=120000)
def wait_mixed(page):
    page.wait_for_function("""()=>{let e=document.querySelector('#tileStatus');return e&&/^MVT · [1-9][0-9]* · PNG · [1-9]/.test(e.innerText)&&!e.innerText.includes('ошибок')}""",timeout=120000)
def visible_magenta(page):
    raw=page.locator('#map').screenshot();image=Image.open(io.BytesIO(raw)).convert('RGB')
    return sum(1 for r,g,b in image.getdata() if r>240 and b>240 and g<20)
def visible_cyan(page):
    image=Image.open(io.BytesIO(page.locator('#map').screenshot())).convert('RGB')
    return sum(1 for r,g,b in image.getdata() if r<20 and g>240 and b>240)
def paths(reqs):return [urllib.parse.urlparse(u).path for u in reqs]

with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d);prepare(root)
    with server(root) as base,sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path=os.environ.get('MAP_BROWSER_EXECUTABLE','/usr/bin/chromium'),args=['--no-sandbox','--disable-dev-shm-usage'])
        for width,height in ([(390,844)] if os.environ.get('MAP_MVT_TEST_MOBILE_ONLY')=='1' else [(1280,800),(390,844)]):
            page=browser.new_page(viewport={'width':width,'height':height},accept_downloads=True);reqs=[];responses=[];errors=[]
            page.on('request',lambda r:reqs.append(r.url));page.on('response',lambda r:responses.append(r) if '/mvt/' in r.url else None);page.on('pageerror',lambda e:errors.append(str(e)))
            page.goto(base+'/?project=mvt-preview',wait_until='domcontentloaded');wait_png(page)
            assert any('/composite/' in u for u in reqs) and not any('/tiles/' in u or '/mvt/' in u for u in reqs),paths(reqs)
            assert visible_magenta(page)>200,'diagnostic polygon missing in unified PNG'
            page.screenshot(path=str(out/f'{width}-single.png'))
            if width<600:page.get_by_role('button',name='Слои',exact=True).first.click()
            before=len(reqs);page.get_by_label('Режим карты').select_option('vector')
            if width<600:page.get_by_role('button',name='Закрыть слои').click()
            wait_mixed(page);current=paths(reqs[before:]);assert any('/mvt/vector/' in u for u in current) and any('/mvt/scale/' in u for u in current),current
            assert all('/tiles/vector/' not in u and '/tiles/scale/' not in u and '/mvt/hidden/' not in u and '/composite/' not in u for u in current),current
            for layer in ['photo','shade','advanced']:assert any('/tiles/'+layer+'/' in u for u in current),current
            assert not any('/mvt/advanced/' in u for u in current),current
            assert visible_magenta(page)>200 and visible_cyan(page)>200,'decoded vector polygons not visibly rendered'
            page.screenshot(path=str(out/f'{width}-mixed.png'))
            # Independently decode an actual nonempty browser MVT response with GDAL.
            nonempty=[r for r in responses if '/mvt/vector/' in r.url and r.status==200 and len(r.body())>0];assert nonempty
            r=nonempty[0];assert r.headers['content-type']=='application/vnd.mapbox-vector-tile' and b'NEVER_CLIENT_ATTRIBUTE' not in r.body()
            match=re.search(r'/mvt/vector/(\d+)/(\d+)/(\d+)\.pbf$',r.url);assert match
            zz,xx,yy=match.groups();pbf=out/f'{width}-actual.pbf';pbf.write_bytes(r.body())
            decoded=subprocess.check_output(['ogrinfo','-al','-geom=YES','-oo',f'X={xx}','-oo',f'Y={yy}','-oo',f'Z={zz}','-oo','CLIP=NO',str(pbf)],text=True);assert 'POLYGON (' in decoded and 'private:' not in decoded
            # At z16 this saved category is no longer visible: no prior z15
            # MVT may remain onscreen or be requested as overzoom fallback.
            before=len(reqs);page.get_by_role('button',name='Приблизить').click();page.wait_for_function("document.querySelector('#zoomLabel').innerText==='z16'")
            for _ in range(120):
                if any('/mvt/vector/16/' in u for u in reqs[before:]):break
                page.wait_for_timeout(200)
            wait_mixed(page);new=paths(reqs[before:]);assert any('/mvt/vector/16/' in u for u in new) and not any('/mvt/vector/15/' in u or '/mvt/scale/' in u for u in new),new
            assert visible_magenta(page)==0 and visible_cyan(page)==0,'prior zoom/category or numeric-scale geometry leaked into z16'
            page.screenshot(path=str(out/f'{width}-zoom16.png'))
            if width<600:page.get_by_role('button',name='Слои',exact=True).first.click()
            page.get_by_role('button',name='JSON',exact=True).click();page.get_by_role('dialog',name='JSON-стиль MapLibre').wait_for();style=json.loads(page.get_by_label('JSON-стиль карты').input_value());assert style['sources']['vector']['type']=='vector' and style['sources']['shade']['type']=='raster'
            page.get_by_role('button',name='Закрыть JSON').click()
            page.get_by_role('button',name='Топография').click();page.get_by_text('Векторный режим недоступен',exact=True).wait_for();before=len(reqs);page.wait_for_timeout(300);assert not any('/mvt/' in u or '/tiles/' in u for u in reqs[before:])
            page.get_by_role('button',name='Стили сервера').click()
            if width<600:page.get_by_role('button',name='Закрыть слои').click()
            wait_mixed(page)
            # Controlled transport failure: an eligible vector must not be
            # silently replaced with its server PNG.
            page.route('**/mvt/vector/**',lambda route:route.fulfill(status=500,content_type='application/json',body='{"error":"controlled fixture fault"}'))
            before=len(reqs);page.get_by_role('button',name='Отдалить').click();page.get_by_text('Замена вектора на PNG не выполнялась.',exact=False).wait_for(timeout=30000)
            assert not any('/tiles/vector/' in u for u in reqs[before:]),paths(reqs[before:]);assert not errors,errors
            assert page.evaluate('document.documentElement.scrollWidth <= innerWidth+1')
            print(width,'actual mixed requests',sum('/mvt/' in u for u in current),'MVT,',sum('/tiles/' in u for u in current),'PNG; decode/pixels/zoom/no hidden fallback PASS',flush=True)
            page.close()
        browser.close()
