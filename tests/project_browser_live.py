"""Optional real built browser + native API project workflow, no external requests.
Requires Python Playwright, Pillow, a built native binary and web/dist.
"""
import json, os, socket, subprocess, tempfile, time, urllib.error, urllib.request
from pathlib import Path
from playwright.sync_api import sync_playwright
ROOT=Path(__file__).resolve().parents[1]
BIN=Path(os.environ.get('PROJECT_BROWSER_BINARY',ROOT/'target/debug/map-tile-render-gpu')).resolve()
DIST=Path(os.environ.get('PROJECT_BROWSER_WEB_DIST',ROOT/'web/dist')).resolve()
SHOTS=Path(os.environ.get('PROJECT_BROWSER_SHOTS','/tmp/map-live-project-shots')); SHOTS.mkdir(parents=True,exist_ok=True)
def get(url):
    with urllib.request.urlopen(url,timeout=10) as r: return json.load(r)
with tempfile.TemporaryDirectory() as work:
    work=Path(work);projects=work/'projects';projects.mkdir();patterns=work/'patterns'
    data={'type':'FeatureCollection','features':[{'type':'Feature','properties':{'name':'Парк'},'geometry':{'type':'Polygon','coordinates':[[[-30,-20],[30,-20],[30,20],[-30,20],[-30,-20]]]}}]}
    (work/'park.geojson').write_text(json.dumps(data))
    style={'fill':[.70,.81,.62,1],'stroke':[.19,.28,.19,1],'point':[.24,.39,.2,1],'width':1,'radius':3,'generalize':False}
    conf={'renderer':'cpu','view':{'lon':0,'lat':0,'zoom':2},'layers':[{'id':'park','title':'Парк · тестовая геометрия','kind':'geojson','path':'park.geojson','style':style}]}
    (work/'config.json').write_text(json.dumps(conf))
    with socket.socket() as sock: sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    url=f'http://127.0.0.1:{port}';prefix='/api/projects/park-a'
    env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_CONFIG=str(work/'config.json'),MAP_BIND=f'127.0.0.1:{port}',MAP_WEB_DIST=str(DIST),MAP_PROJECTS_DIR=str(projects),MAP_PATTERNS_DIR=str(patterns),MAP_RENDERER='cpu',MAP_AI_ENABLE='0')
    with (SHOTS/'server.log').open('w') as log:
        proc=subprocess.Popen([str(BIN)],cwd=ROOT,env=env,stdout=log,stderr=log)
        try:
            for i in range(120):
                if proc.poll() is not None: raise RuntimeError('server exited')
                try:
                    assert get(url+'/healthz')['status']=='ok';break
                except (OSError,ValueError):time.sleep(.25)
            else:raise RuntimeError('startup timeout')
            with sync_playwright() as pw:
                browser=pw.chromium.launch(executable_path=os.environ.get('MAP_BROWSER_EXECUTABLE'),args=['--no-sandbox','--disable-dev-shm-usage'])
                page=browser.new_page(viewport={'width':1366,'height':800});page.set_default_timeout(60000)
                errors=[];paths=[];page.on('pageerror',lambda e:errors.append(str(e)));page.on('response',lambda r:paths.append((r.url,r.status)))
                page.goto(url);page.locator('#health[data-status=ok]').wait_for();page.get_by_role('button',name='Создать проект').click()
                page.get_by_label('Название проекта').fill('Парк A');page.get_by_label('Идентификатор проекта').fill('park-a')
                page.get_by_role('button',name='Создать и открыть').click();page.wait_for_url('**/*project=park-a');page.locator('#health[data-status=ok]').wait_for()
                page.locator('.layer-name').filter(has_text='Парк').click();page.get_by_role('button',name='Создать / загрузить узор').click()
                with page.expect_response(lambda r:r.url.endswith(prefix+'/patterns') and r.status==200) as response:
                    page.get_by_role('button',name='Проверить и сохранить').click()
                asset=response.value.json()['asset_id'];page.get_by_alt_text('Проверенный узор').wait_for();page.get_by_role('button',name='Выбрать узор').click()
                page.get_by_role('button',name='Применить',exact=True).click()
                page.get_by_role('button',name='Сохранить настройки проекта',exact=True).click()
                page.get_by_text('Настройки сохранены в проекте.',exact=False).wait_for()
                active=get(url+prefix)['active'];assert active['nodes'][0]['style']['pattern']['asset_id']==asset
                page.get_by_role('button',name='Источники и группы').click();page.get_by_role('dialog',name='Редактор структуры проекта').wait_for();page.screenshot(path=str(SHOTS/'project-structure.png'))
                page.keyboard.press('Escape');page.get_by_role('dialog',name='Редактор структуры проекта').wait_for(state='detached')
                page.wait_for_function("document.querySelector('#tileStatus')?.innerText.includes('PNG') && /[1-9]\\d* получено/.test(document.querySelector('#tileStatus').innerText)")
                page.screenshot(path=str(SHOTS/'project-native.png'))
                assert not errors,errors;assert page.evaluate('document.documentElement.scrollWidth===innerWidth')
                assert any(prefix+'/tiles/' in path and status==200 for path,status in paths),paths[-10:]
                try: get(url+'/patterns/'+asset);raise AssertionError('project symbol visible globally')
                except urllib.error.HTTPError as e:assert e.code==404
                print('NATIVE React project creation, pattern upload, apply/save, structure, isolated PNG and map rendering: OK',flush=True)
                browser.close()
        finally:proc.terminate();proc.wait(timeout=20)
