#!/usr/bin/env python3
"""Real Studio project selection, one cache control, native PNG and raw Tegola MapLibre."""
import contextlib, io, json, math, os, pathlib, shutil, socket, subprocess, sys, tempfile, time
from urllib.request import urlopen
from PIL import Image
from playwright.sync_api import sync_playwright
ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(sys.argv[1]).resolve();GO=pathlib.Path(sys.argv[2]).resolve();OUT=pathlib.Path(sys.argv[3]).resolve();OUT.mkdir(parents=True,exist_ok=True)
def get(base,path):
    with urlopen(base+path,timeout=60) as r:return json.load(r)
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
                    panel.get_by_role('button',name='Проверить совместимость').click()
                    panel.get_by_text('План совместим с PBF',exact=True).wait_for(timeout=60000)
                    panel.get_by_role('button',name='Активировать Tegola',exact=True).click()
                    panel.get_by_text('Tegola активен',exact=True).wait_for(timeout=120000)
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
                    assert not errors,errors
                    print('TEGOLA_STUDIO_ACTUAL_PASS root project CTA, clone saved project, prepare+activate, single cache, desktop/mobile real raw PBF')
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
