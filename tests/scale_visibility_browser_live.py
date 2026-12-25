"""Optional actual native project API + built React scale editor/browser check.
Run with SCALE_BROWSER_BINARY, SCALE_BROWSER_WEB_DIST, MAP_BROWSER_EXECUTABLE.
Uses a local synthetic polygon, not an external data source.
"""
import io,json,os,socket,subprocess,tempfile,time,urllib.request,urllib.parse,urllib.error,zipfile
from pathlib import Path
from PIL import Image
from playwright.sync_api import sync_playwright

ROOT=Path(__file__).resolve().parents[1]
BIN=Path(os.environ.get('SCALE_BROWSER_BINARY',ROOT/'target/debug/map-tile-render-gpu')).resolve()
DIST=Path(os.environ.get('SCALE_BROWSER_WEB_DIST',ROOT/'web/dist')).resolve()
SHOTS=Path(os.environ.get('SCALE_BROWSER_SHOTS','/tmp/map-scale-live-shots')); SHOTS.mkdir(parents=True,exist_ok=True)
def read_retry(request,timeout=10):
    # Browser tiles can momentarily occupy the bounded native renderer. Retry
    # only documented 503 backpressure, never hide other request failures.
    for i in range(20):
        try:
            with urllib.request.urlopen(request,timeout=timeout) as r:return r.read()
        except urllib.error.HTTPError as e:
            if e.code!=503 or i==19:raise
            e.close();time.sleep(.25)
def get(url):return read_retry(url)
def data(url): return json.loads(get(url))
def rgba(b): return Image.open(io.BytesIO(b)).convert('RGBA')
def tile(url,z):
    x=2**(z-1)
    return rgba(get(f'{url}/tiles/park/{z}/{x}/{x}.png?renderer=cpu'))
def composite(url,z):
    x=2**(z-1)
    return rgba(get(f'{url}/composite/{z}/{x}/{x}.png?renderer=cpu&layers=park'))
def zip_tile(url,z,shared=False):
    x=2**(z-1)
    req={'zoom':z,'tile_range':{'x_min':x,'x_max':x,'y_min':x,'y_max':x},'layers':[{'id':'park'}],'renderer':'cpu'}
    if shared:req['shared_declutter']={'buffer':4,'priorities':[0]}
    request=urllib.request.Request(url+'/exports/xyz',data=json.dumps(req).encode(),headers={'Content-Type':'application/json'},method='POST')
    payload=read_retry(request,timeout=30)
    with zipfile.ZipFile(io.BytesIO(payload)) as archive:
        assert json.loads(archive.read('manifest.json'))['complete']
        return rgba(archive.read(f'{"composite" if shared else "park"}/{z}/{x}/{x}.png'))
def wms(url,z,shared=False):
    span=40075016.685578488/2**z
    q=dict(SERVICE='WMS',REQUEST='GetMap',VERSION='1.3.0',CRS='EPSG:3857',BBOX=f'0,{-span},{span},0',WIDTH='256',HEIGHT='256',LAYERS='park',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu')
    if shared:q['DECLUTTER']='shared'
    return rgba(get(url+'/wms?'+urllib.parse.urlencode(q)))
with tempfile.TemporaryDirectory() as work:
    work=Path(work);projects=work/'projects';projects.mkdir()
    polygon={'type':'FeatureCollection','features':[{'type':'Feature','properties':{'name':'Парк'},'geometry':{'type':'Polygon','coordinates':[[[-1,-1],[1,-1],[1,1],[-1,1],[-1,-1]]]}}]}
    (work/'park.geojson').write_text(json.dumps(polygon))
    style={'fill':[.25,.64,.41,1],'stroke':[.19,.28,.19,1],'point':[.24,.39,.2,1],'width':1,'radius':3,'generalize':False}
    conf={'renderer':'cpu','view':{'lon':0,'lat':0,'zoom':12},'layers':[{'id':'park','title':'Парк','kind':'geojson','path':'park.geojson','style':style,'min_scale_denominator':10000,'max_scale_denominator':500000}]}
    (work/'config.json').write_text(json.dumps(conf))
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    url=f'http://127.0.0.1:{port}';prefix='/api/projects/visibility'
    env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_CONFIG=str(work/'config.json'),MAP_BIND=f'127.0.0.1:{port}',MAP_WEB_DIST=str(DIST),MAP_PROJECTS_DIR=str(projects),MAP_PATTERNS_DIR=str(work/'patterns'),MAP_RENDERER='cpu',MAP_AI_ENABLE='0')
    with (SHOTS/'server.log').open('w') as log:
        proc=subprocess.Popen([str(BIN)],cwd=ROOT,env=env,stdout=log,stderr=log)
        try:
            for i in range(120):
                if proc.poll() is not None:raise RuntimeError('server exited')
                try:
                    if data(url+'/healthz')['status']=='ok':break
                except (OSError,ValueError):time.sleep(.25)
            else:raise RuntimeError('startup timeout')
            with sync_playwright() as pw:
                browser=pw.chromium.launch(executable_path=os.environ.get('MAP_BROWSER_EXECUTABLE'),args=['--no-sandbox','--disable-dev-shm-usage'])
                errors=[]
                desktop=browser.new_context(viewport={'width':1366,'height':900})
                page=desktop.new_page();page.set_default_timeout(60000);page.on('pageerror',lambda e:errors.append(str(e)))
                page.goto(url);page.locator('#health[data-status=ok]').wait_for()
                page.get_by_role('button',name='Создать проект').click()
                page.get_by_label('Название проекта').fill('Видимость по масштабу')
                page.get_by_label('Идентификатор проекта').fill('visibility')
                page.get_by_role('button',name='Создать и открыть').click()
                page.wait_for_url('**/*project=visibility');page.locator('#health[data-status=ok]').wait_for()
                page.get_by_role('button',name='Источники и группы').click()
                dialog=page.get_by_role('dialog',name='Редактор структуры проекта');dialog.wait_for()
                dialog.get_by_label('Тип узла').select_option('group')
                dialog.get_by_label('Идентификатор узла').fill('limits')
                dialog.get_by_label('Название узла',exact=True).fill('Городские объекты')
                dialog.get_by_role('button',name='Добавить группу',exact=True).click()
                dialog.get_by_label('Готовый масштаб при отдалении').select_option('100000')
                dialog.locator('.structure-node').filter(has_text='Парк').click()
                dialog.get_by_label('Переместить узел').select_option('limits')
                dialog.get_by_label('Готовый масштаб при приближении').select_option('25000')
                dialog.get_by_label('Готовый масштаб при отдалении').select_option('200000')
                assert dialog.get_by_label('Граница при приближении').input_value()=='25000'
                assert dialog.get_by_label('Граница при отдалении').input_value()=='200000'
                assert '100' in dialog.locator('.scale-effective').inner_text()
                dialog.locator('.scale-visibility').scroll_into_view_if_needed()
                dialog.locator('.scale-visibility').screenshot(path=str(SHOTS/'desktop-scale-options.png'))
                dialog.get_by_role('button',name='Активировать изменения').click();dialog.wait_for(state='detached')
                active=data(url+prefix)['active'];assert active['nodes'][0]['max_scale_denominator']==100000
                assert active['nodes'][0]['children'][0]['min_scale_denominator']==25000
                assert active['nodes'][0]['children'][0]['max_scale_denominator']==200000
                layer=data(url+prefix+'/layers')[0]
                assert layer['min_scale_denominator']==25000 and layer['max_scale_denominator']==100000,layer
                assert tile(url+prefix,12).getchannel('A').getextrema()==(0,0)
                assert tile(url+prefix,13).getpixel((128,128))[3]==255
                # Exact source/group/leaf gates across ordinary and shared paths.
                for painter in [composite,wms,lambda u,z:wms(u,z,True),lambda u,z:zip_tile(u,z,True)]:
                    assert painter(url+prefix,12).getchannel('A').getextrema()==(0,0)
                    assert painter(url+prefix,13).getpixel((128,128))[3]==255
                assert zip_tile(url+prefix,13).getpixel((128,128))[3]==255
                page.get_by_text('На этом масштабе нет видимых слоёв').wait_for()
                page.screenshot(path=str(SHOTS/'desktop-hidden.png'))
                page.get_by_role('button',name='Приблизить',exact=True).click()
                page.wait_for_function("document.querySelector('#zoomLabel')?.innerText==='z13' && !document.querySelector('.map-empty')")
                page.wait_for_function("document.querySelector('#tileStatus')?.innerText.includes('PNG') && /[1-9]\\d* получено/.test(document.querySelector('#tileStatus').innerText)")
                page.screenshot(path=str(SHOTS/'desktop-visible.png'))
                desktop.close()
                mobile=browser.new_context(viewport={'width':390,'height':844},is_mobile=True,has_touch=True)
                page=mobile.new_page();page.set_default_timeout(60000);page.on('pageerror',lambda e:errors.append(str(e)))
                page.goto(url+'/?project=visibility');page.locator('#health[data-status=ok]').wait_for()
                page.locator('#mobileToggle').click();page.get_by_role('button',name='Источники и группы').click()
                dialog=page.get_by_role('dialog',name='Редактор структуры проекта');dialog.wait_for()
                dialog.locator('.structure-node').filter(has_text='Парк').click()
                assert dialog.get_by_label('Граница при приближении').input_value()=='25000'
                assert dialog.get_by_label('Граница при отдалении').input_value()=='200000'
                assert '100' in dialog.locator('.scale-effective').inner_text()
                box=dialog.bounding_box();assert box and box['x']>=0 and box['x']+box['width']<=391 and box['height']<=844,box
                assert page.evaluate('document.documentElement.scrollWidth===innerWidth')
                dialog.locator('.scale-visibility').scroll_into_view_if_needed()
                page.screenshot(path=str(SHOTS/'mobile-scale-options.png'))
                dialog.get_by_role('button',name='Сбросить ограничения').click()
                assert dialog.get_by_label('Граница при приближении').input_value()==''
                assert dialog.get_by_label('Граница при отдалении').input_value()==''
                assert '100' in dialog.locator('.scale-effective').inner_text()
                dialog.get_by_role('button',name='Отмена',exact=True).click();dialog.wait_for(state='detached')
                assert data(url+prefix)['active']==active
                assert not errors,errors
                print('NATIVE React scale editor: group+leaf+source intersection, presets, real XYZ/shared XYZ/WMS 1.3/shared WMS/ZIP visibility, zoom transition, mobile reload/reset/cancel: OK',flush=True)
                mobile.close();browser.close()
        finally:proc.terminate();proc.wait(timeout=20)
