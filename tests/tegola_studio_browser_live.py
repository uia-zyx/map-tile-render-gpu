#!/usr/bin/env python3
"""Real Studio project selection, one cache control, native PNG and raw Tegola MapLibre."""
import contextlib, io, json, math, os, pathlib, shutil, socket, subprocess, sys, tempfile, time
from urllib.request import urlopen,Request
from PIL import Image
from playwright.sync_api import sync_playwright
ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(sys.argv[1]).resolve();GO=pathlib.Path(sys.argv[2]).resolve();OUT=pathlib.Path(sys.argv[3]).resolve();OUT.mkdir(parents=True,exist_ok=True)
def get(base,path):
    with urlopen(base+path,timeout=60) as r:return json.load(r)
def mutate(base,path,body,method='POST'):
    req=Request(base+path,data=json.dumps(body).encode(),headers={'Content-Type':'application/json'},method=method)
    with urlopen(req,timeout=60) as r:return json.load(r)
def run():
    with tempfile.TemporaryDirectory() as td:
        root=pathlib.Path(td)
        for name in ('projects','export','cache','ipc'): (root/name).mkdir(mode=0o700)
        with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
        base=f'http://127.0.0.1:{port}';lon=(5000.5/16384)*360-180;lat=math.degrees(math.atan(math.sinh(math.pi*(1-2*5000.5/16384))))
        cfg={'renderer':'cpu','view':{'lon':lon,'lat':lat,'zoom':14},'layers':[{'id':'park','title':'Park','kind':'postgis','style':{'generalize':False,'fill':[1,0,1,1],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0}}],
            'catalog':{'sources':[{'id':'fixture','title':'Read-only fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':'parks','schema':'map_tile_test','table':'tegola_polygons','geometry_column':'geom'}]}],'trees':[{'source_id':'fixture','table_id':'parks','nodes':[{'kind':'layer','layer_id':'park','filter':{'op':'eq','column':'active','value':True}}]}]}}
        conf=root/'config.json';conf.write_text(json.dumps(cfg))
        env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
        env.update(MAP_CONFIG=str(conf),MAP_BIND=f'127.0.0.1:{port}',MAP_WEB_DIST=str(ROOT/'web/dist'),MAP_PROJECTS_DIR=str(root/'projects'),MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),MAP_TEGOLA_IPC_BINARY=str(GO),MAP_TEGOLA_ACTIVATION='1',MAP_MVT_ENABLE='1',MAP_TEGOLA_EXTERNAL_REVISIONS_JSON='{"fixture":"fixture-v1"}',MAP_TILEJSON_ORIGIN=base)
        with (root/'server.log').open('wb') as log:
            proc=subprocess.Popen([str(BIN)],cwd=ROOT,env=env,stdout=log,stderr=log)
            try:
                for _ in range(200):
                    assert proc.poll() is None
                    try:
                        if get(base,'/healthz')['status']=='ok':break
                    except OSError:pass
                    time.sleep(.15)
                else:raise AssertionError('server not ready')
                with sync_playwright() as pw:
                    browser=pw.chromium.launch(executable_path=shutil.which('google-chrome') or shutil.which('chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader'])
                    page=browser.new_page(viewport={'width':1280,'height':900});requests=[];responses=[];errors=[]
                    page.on('request',lambda r:requests.append(r.url));page.on('response',lambda r:responses.append((r.url,r.status)));page.on('pageerror',lambda e:errors.append(str(e)))
                    page.goto(base+'/studio?lang=ru')
                    page.locator('#health[data-status=ok]').wait_for(state='attached')
                    page.get_by_text('Park',exact=True).first.wait_for()
                    page.get_by_role('button',name='PBF + JSON',exact=True).click()
                    page.get_by_text('Для PBF из PostGIS выберите или создайте сохранённый проект.',exact=True).wait_for()
                    page.locator('.maplibre-blocked').get_by_role('button',name='Создать или выбрать проект').click()
                    page.get_by_role('button',name='Создать проект',exact=True).click()
                    page.get_by_label('Название проекта',exact=True).fill('Tegola UI')
                    page.get_by_role('button',name='Создать и открыть').click()
                    page.wait_for_url('**/*project=tegola-ui*')
                    panel=page.get_by_role('region',name='Tegola');panel.wait_for()
                    assert page.get_by_text('Компактный z20–22',exact=False).count()==0
                    # Intentional create/select must prepare automatically; no
                    # manual plan or activation click is needed.
                    panel.get_by_text('Tegola активен',exact=True).wait_for(timeout=120000)
                    assert any('/api/projects/tegola-ui/tegola/plan' in u for u in requests)
                    assert any('/api/projects/tegola-ui/tegola/activate' in u for u in requests)
                    status=get(base,'/api/projects/tegola-ui/tegola/status')
                    assert status['available'] and status['map'] and status['style_revision']
                    page.screenshot(path=str(OUT/'tegola-single-cache.png'))
                    for w,h in ((1280,900),(390,844)):
                        page.set_viewport_size({'width':w,'height':h});page.goto(base+'/studio?project=tegola-ui&lang=ru')
                        page.locator('#health[data-status=ok]').wait_for(state='attached')
                        page.wait_for_function("document.querySelector('#tileStatus')?.innerText.match(/^PNG · [1-9]/)",timeout=120000)
                        native=page.locator('#map').screenshot(path=str(OUT/f'tegola-png-{w}.png'))
                        assert sum(r>235 and b>235 and g<25 for r,g,b in Image.open(io.BytesIO(native)).convert('RGB').getdata())>100,w
                        before=len(requests);page.get_by_role('button',name='PBF + JSON',exact=True).click()
                        page.wait_for_function("document.querySelector('[data-vector-state=ready],[data-vector-state=error]')!==null",timeout=120000)
                        assert page.locator('[data-vector-state=ready]').count()==1,(page.locator('.maplibre-state').inner_text(),responses[-20:])
                        image=page.locator('.maplibre-host').screenshot(path=str(OUT/f'tegola-studio-{w}.png'))
                        pixels=list(Image.open(io.BytesIO(image)).convert('RGB').getdata())
                        assert sum(r>235 and b>235 and g<25 for r,g,b in pixels)>100,w
                        urls=requests[before:];assert any('/tegola/style.json?' in u for u in urls) and any('/tegola/tiles/14/' in u for u in urls),urls
                        assert not any('/mvt-composite/' in u for u in urls),urls
                    # A preserved richer paint (native multiply blend) can
                    # be used from the same cache, without false PBF success.
                    page.set_viewport_size({'width':1280,'height':900})
                    rich='/api/projects/tegola-rich'
                    draft=mutate(base,rich,{'title':'Tegola rich','clone_configured':True})['active']
                    def leaf(nodes):
                        for node in nodes:
                            if node['kind']=='layer':return node
                            if node['kind']=='group':
                                found=leaf(node['children'])
                                if found:return found
                    leaf(draft['nodes'])['blend_mode']='multiply'
                    saved=mutate(base,rich,draft,'PUT');rich_revision=saved['revision']
                    page.goto(base+'/studio?project=tegola-rich&lang=ru')
                    page.locator('#health[data-status=ok]').wait_for(state='attached')
                    page.locator('.tegola-map-preparation').get_by_role('button',name='Подготовить кеш Tegola').click()
                    page.wait_for_function("!document.querySelector('.tegola-map-preparation')",timeout=120000)
                    rich_status=get(base,rich+'/tegola/status')
                    assert rich_status['available'] and rich_status['maplibre_unsupported'] is True and rich_status['style_revision']==rich_revision,rich_status
                    page.wait_for_function("document.querySelector('#tileStatus')?.innerText.match(/^PNG · [1-9]/)",timeout=120000)
                    image=page.locator('#map').screenshot(path=str(OUT/'tegola-rich-native-png.png'))
                    assert sum(r>150 and b>150 and g<100 for r,g,b in Image.open(io.BytesIO(image)).convert('RGB').getdata())>100
                    before=len(requests);page.get_by_role('button',name='PBF + JSON',exact=True).click()
                    page.get_by_text('Полный стиль доступен в PNG; PBF не воспроизводит все элементы.',exact=True).wait_for()
                    assert page.get_by_role('button',name='PNG',exact=True).get_attribute('aria-pressed')=='true'
                    assert not any('/tegola/style.json?' in u or '/mvt-composite/' in u for u in requests[before:])
                    assert get(base,rich)['revision']==rich_revision and get(base,rich)['active']==saved['active']
                    page.screenshot(path=str(OUT/'tegola-rich-pbf-limitation.png'))
                    # A genuinely unsupported native geometry profile must
                    # not activate or alter the saved project.
                    blocked='/api/projects/tegola-blocked'
                    draft=mutate(base,blocked,{'title':'Tegola blocked','clone_configured':True})['active']
                    leaf(draft['nodes'])['style']['generalize']=True
                    saved=mutate(base,blocked,draft,'PUT')
                    page.goto(base+'/studio?project=tegola-blocked&lang=ru')
                    page.locator('#health[data-status=ok]').wait_for(state='attached')
                    before=len(requests)
                    page.locator('.tegola-map-preparation').get_by_role('button',name='Подготовить кеш Tegola').click()
                    page.get_by_text('Подготовка заблокирована: сохранённый стиль не изменён.',exact=True).wait_for(timeout=60000)
                    assert not any('/tegola/activate' in u for u in requests[before:])
                    assert not get(base,blocked+'/tegola/status')['selected']
                    assert get(base,blocked)['revision']==saved['revision'] and get(base,blocked)['active']==saved['active']
                    # The exact real compiler reason is retained and linked
                    # to the editable layer; no project revision is changed.
                    plan=page.locator('.tegola-map-preparation .tegola-plan')
                    assert plan.count()==1
                    blocked_leaf=leaf(draft['nodes'])
                    # The actual plan has two distinct reasons for Park;
                    # both remain visible as separate diagnostics. A layer
                    # link may occur once in each reason group.
                    reason=plan.locator('details > div').filter(has_text='(polygon_complete_geometry_generalization)')
                    coverage=plan.locator('details > div').filter(has_text='(shared_extent_requires_covered_viewport)')
                    assert reason.count()==1 and coverage.count()==1
                    for group in (reason,coverage):
                        details=group.locator('..')
                        if details.get_attribute('open') is None:details.locator('summary').click()
                        assert group.get_by_role('button',name='Открыть слой на карте '+blocked_leaf['title'],exact=True).count()==1
                    reason_button=reason.get_by_role('button',name='Открыть слой на карте '+blocked_leaf['title'],exact=True)
                    reason_button.wait_for()
                    page.screenshot(path=str(OUT/'tegola-native-blocker.png'))
                    reason_button.click()
                    inspector=page.locator('#studio-dock-right .selected-title h2')
                    inspector.wait_for()
                    assert inspector.inner_text()==blocked_leaf['title']
                    assert page.locator('[data-node-id="'+blocked_leaf['id']+'"].selected').count()==1
                    assert get(base,blocked)['revision']==saved['revision'] and get(base,blocked)['active']==saved['active']
                    page.screenshot(path=str(OUT/'tegola-native-blocker-inspector.png'))
                    assert not errors,errors
                    print('TEGOLA_STUDIO_ACTUAL_PASS root project CTA, intentional selection automatic preparation, one-click map preparation, rich PNG preserved, blocked native no activation, desktop/mobile real raw PBF')
                    browser.close()
            finally:
                proc.terminate()
                try:proc.wait(timeout=20)
                except subprocess.TimeoutExpired:proc.kill();proc.wait()
                # Redact DSN/password from the actual fixture log.
                from urllib.parse import urlsplit
                uri=env['MAP_TILE_TEST_POSTGIS_DSN'];pw=urlsplit(uri).password
                text=(root/'server.log').read_text(errors='replace').replace(uri,'<redacted>')
                if pw:text=text.replace(pw,'<redacted>')
                (OUT/'tegola-studio.log').write_text(text)
if __name__=='__main__':run()
