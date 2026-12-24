#!/usr/bin/env python3
"""Optional actual-browser smoke. Requires Playwright + Chromium.
Run npm ci/build --prefix web; cargo build --locked; python web/tests/real_backend_smoke.py.
Set MAP_CHROMIUM to a system Chromium executable when not using Playwright's own browser.
No external provider calls; starts an isolated loopback Rust process."""
from pathlib import Path
from urllib.request import urlopen
from zipfile import ZipFile
from playwright.sync_api import sync_playwright
import subprocess,os,json,time,socket,tempfile,argparse
root=Path(__file__).resolve().parents[2]
parser=argparse.ArgumentParser(description='Actual React/Rust browser smoke')
parser.add_argument('--binary',type=Path,default=root/'target/debug/map-tile-render-gpu')
parser.add_argument('--shots',type=Path,default=None)
opts=parser.parse_args()
shots=opts.shots or Path(tempfile.mkdtemp(prefix='map-react-shots-'));shots.mkdir(parents=True,exist_ok=True)
print('Screenshots:',shots,flush=True)
with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
base='http://127.0.0.1:'+str(port)
env={k:v for k,v in os.environ.items() if not k.startswith('MAP_AI_') and 'OPENAI' not in k}
env.update(MAP_BIND=f'127.0.0.1:{port}',MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_WEB_DIST=str(root/'web/dist'),RUST_LOG='warn')
with (shots/'server.log').open('w') as log:
 process=subprocess.Popen([str(opts.binary.resolve())],cwd=root,env=env,stdout=log,stderr=log)
 try:
  for _ in range(120):
   try:
    with urlopen(base+'/healthz',timeout=1) as r:health=json.load(r)
    break
   except:time.sleep(.25)
  else:raise RuntimeError('Rust backend failed to start')
  print('DIRECT HEALTH',health,flush=True)
  with sync_playwright() as pw:
   launch={'args':['--no-sandbox','--disable-dev-shm-usage']}
   if os.getenv('MAP_CHROMIUM'):launch['executable_path']=os.environ['MAP_CHROMIUM']
   b=pw.chromium.launch(**launch)
   ctx=b.new_context(viewport={'width':1366,'height':768},color_scheme='light')
   p=ctx.new_page();p.set_default_timeout(120000);errors=[];records=[]
   p.on('pageerror',lambda e: errors.append(str(e)))
   p.on('response',lambda res:records.append((res.url,res.status)))
   p.goto(base.rstrip('/')+'/studio',wait_until='domcontentloaded');p.locator('#health[data-status=ok]').wait_for()
   p.wait_for_function("document.querySelectorAll('.layer-row').length>=6")
   p.get_by_label('Бумажный фон',exact=True).first.check()
   p.wait_for_function("document.querySelector('#tileStatus').innerText.includes('PNG') && /[1-9]\\d* получено/.test(document.querySelector('#tileStatus').innerText)",timeout=120000)
   p.wait_for_timeout(1200)
   print('DIRECT MAP',p.locator('#tileStatus').inner_text(),len(records),flush=True)
   p.screenshot(path=str(shots/'real-map.png'))
   assert p.evaluate('document.documentElement.scrollWidth===innerWidth')
   assert sum(1 for path,status in records if '/tiles/' in path and status==200)>=6
   assert any('/assets/' in path and status==200 for path,status in records)
   p.locator('.layer-name').filter(has_text='Объекты · демо').click()
   p.get_by_text('Точки',exact=True).wait_for()
   assert p.get_by_text('Полигоны',exact=True).count()==0
   assert p.get_by_text('Линии и границы',exact=True).count()==0
   p.get_by_text('Данные и фильтры',exact=True).click()
   p.get_by_text('Объекты с геометрией',exact=True).wait_for()
   assert p.locator('dl.metadata-grid').get_by_text('5',exact=True).count()==1
   assert p.locator('dl.metadata-grid').get_by_text('Point',exact=True).count()==1
   p.get_by_text('Данные и фильтры',exact=True).scroll_into_view_if_needed()
   p.screenshot(path=str(shots/'point-metadata.png'))
   p.locator('.layer-name').filter(has_text='Лес и парки · демо').click()
   p.get_by_text('Полигоны',exact=True).wait_for()
   assert p.get_by_text('Точки',exact=True).count()==0
   assert p.get_by_role('checkbox',name='Штриховка полигона').is_checked()
   p.locator('.layer-name').filter(has_text='Дороги · демо').click()
   p.get_by_text('Линии и границы',exact=True).wait_for()
   assert p.get_by_text('Полигоны',exact=True).count()==0
   assert p.get_by_text('Точки',exact=True).count()==0
   assert p.get_by_role('checkbox',name='Внешняя обводка линии').is_checked()
   assert not errors,errors
   print('DIRECT METADATA: real point count 5; Point/Polygon/LineString controls correct; no page errors or overflow',flush=True)
   ctx.close();b.close()
 finally:
  process.terminate()
  try:process.wait(timeout=10)
  except:process.kill()
