#!/usr/bin/env python3
"""Real browser presentation regression. Run with MAP_CHROMIUM=/path/to/chromium."""
import json,os,socket,subprocess,tempfile,time
from pathlib import Path
from urllib.request import urlopen
from playwright.sync_api import sync_playwright

root=Path(__file__).resolve().parents[2]
with tempfile.TemporaryDirectory() as work:
    with socket.socket() as sock:
        sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    url=f'http://127.0.0.1:{port}'
    env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_WEB_DIST=str(root/'web/dist'))
    proc=subprocess.Popen([str(root/'target/debug/map-tile-render-gpu')],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for i in range(120):
            try:
                with urlopen(url+'/healthz',timeout=1) as r:assert json.load(r)['status']=='ok'
                break
            except Exception:
                if proc.poll() is not None:raise RuntimeError('server exited')
                time.sleep(.25)
        else:raise RuntimeError('server not ready')
        with sync_playwright() as pw:
            browser=pw.chromium.launch(executable_path=os.getenv('MAP_CHROMIUM'),args=['--no-sandbox','--disable-dev-shm-usage'])
            for size in ({'width':1440,'height':900},{'width':390,'height':844}):
                page=browser.new_page(viewport=size,color_scheme='light')
                errors=[];page.on('pageerror',lambda e:errors.append(str(e)))
                page.goto(url)
                page.get_by_role('heading',name='Геоданные. Видимые детали.').wait_for()
                page.wait_for_function("Array.from(document.querySelectorAll('.landing img')).every(el=>el.complete&&el.naturalWidth>0)")
                # All media is locally served; Chromium may not ship H264 in standalone builds.
                resp=page.request.get(url+'/assets/showcase/showcase.mp4')
                assert resp.ok and 'video/mp4' in resp.headers['content-type'] and len(resp.body())>10000
                assert page.get_by_role('video').count() or page.locator('video').count()==1
                assert page.evaluate("document.querySelector('.landing').scrollWidth<=innerWidth")
                assert not errors,errors
                if size['width']==1440 and os.getenv('MAP_SHOWCASE_SHOT'):
                    page.screenshot(path=os.environ['MAP_SHOWCASE_SHOT'])
                page.get_by_role('link',name='Открыть Map Studio').click()
                page.locator('#health[data-status=ok]').wait_for()
                assert page.url.endswith('/studio')
                page.close()
            browser.close()
        print('PASS: responsive landing, local map gallery and video, usable studio navigation')
    finally:
        proc.terminate();proc.wait(timeout=10)
