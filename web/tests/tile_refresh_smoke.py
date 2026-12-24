"""Focused production React refresh regression with delayed local PNG fixture.
Run npm build first, then CHROME_BINARY=... python web/tests/tile_refresh_smoke.py.
"""
from playwright.sync_api import sync_playwright
from PIL import Image
from io import BytesIO
from pathlib import Path
from http.server import SimpleHTTPRequestHandler,ThreadingHTTPServer
from functools import partial
from threading import Thread
from urllib.parse import urlparse
import os,time,re

dist=Path(__file__).resolve().parents[1]/'dist'
server=ThreadingHTTPServer(('127.0.0.1',0),partial(SimpleHTTPRequestHandler,directory=str(dist)))
Thread(target=server.serve_forever,daemon=True).start();base=f'http://127.0.0.1:{server.server_port}'
img=BytesIO();Image.new('RGBA',(256,256),(151,185,126,180)).save(img,format='PNG');png=img.getvalue()
layers=[{'id':'land','title':'Земля','kind':'geojson','visible':True,'opacity':1,'min_zoom':0,'max_zoom':22,'style':{'fill':[.6,.7,.5,1],'stroke':[.2,.3,.2,1],'point':[.2,.3,.2,1],'width':1,'radius':3,'generalize':True}}]
requests=[]
def route(r):
 path=urlparse(r.request.url).path
 if path=='/healthz':r.fulfill(json={'status':'ok','backend':'cpu','gpu_available':False,'view':{'lon':37.6,'lat':55.75,'zoom':14}});return
 if path=='/layers':r.fulfill(json=layers);return
 if path=='/api/catalog':r.fulfill(json={'sources':[],'trees':[]});return
 if path.startswith('/tiles/'):
  requests.append(r.request.url);time.sleep(.02);r.fulfill(body=png,content_type='image/png');return
 if path.startswith('/ai/'):r.fulfill(status=404,json={});return
 r.continue_()
with sync_playwright() as pw:
 binary=os.environ.get('CHROME_BINARY');b=pw.chromium.launch(**({'executable_path':binary} if binary else {}),args=['--no-sandbox','--disable-dev-shm-usage'])
 c=b.new_context(viewport={'width':1024,'height':650});p=c.new_page();errors=[];p.on('pageerror',lambda e:errors.append(str(e)));c.route(base+'/**',route)
 p.goto(base.rstrip('/')+'/studio',wait_until='domcontentloaded');p.locator('#health[data-status=ok]').wait_for();p.wait_for_function("document.querySelector('#zoomLabel')?.innerText==='z14'")
 stable="document.querySelector('#tileStatus')?.innerText.includes('PNG') && /[1-9]\\d* получено/.test(document.querySelector('#tileStatus').innerText)"
 p.wait_for_function(stable,timeout=60000);p.wait_for_timeout(500)
 assert len(requests)>0 and len(requests)==len(set(requests)),('duplicate initial tiles',requests)
 for i in range(2):
  prev=len(requests);p.get_by_role('button',name='Обновить каталог',exact=True).click()
  for _ in range(40):
   p.wait_for_timeout(250)
   if len(requests)>prev:break
  p.wait_for_function(stable,timeout=60000);p.wait_for_timeout(500)
  assert len(requests)>prev,('no refresh',prev,len(requests));assert len(requests[prev:])==len(set(requests[prev:])),('duplicate refreshed tiles',requests[prev:]);assert 'ошибок' not in p.locator('#tileStatus').inner_text()
 assert not errors,errors
 print('tile refresh PASS',len(requests),'requests, no initial/refresh duplicate URLs, status settled, no errors',flush=True)
 c.close();b.close()
server.shutdown()
