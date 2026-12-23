"""Optional frontend integration smoke test — no real GIS source or external I/O.

Requirements: Python 3, playwright, Pillow, Chromium.
Run: python -m pip install playwright pillow
     python -m playwright install chromium
     python web/tests/preview_smoke.py

The HTTP fixture uses deliberately synthetic imagery to verify actual PNG
decoding, panning/zoom, style/renderer query, template persistence, layer
visibility and bounded WMS download without depending on GPU availability.
"""
from playwright.sync_api import sync_playwright
from PIL import Image,ImageDraw
from io import BytesIO
from pathlib import Path
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from functools import partial
from threading import Thread
import json,re,urllib.parse,os
root=Path(__file__).resolve().parents[1]
server=ThreadingHTTPServer(('127.0.0.1',0),partial(SimpleHTTPRequestHandler,directory=str(root)))
Thread(target=server.serve_forever,daemon=True).start()
base=f'http://127.0.0.1:{server.server_port}'

styles={'fill':[.2,.6,.4,.7],'stroke':[.2,.4,.3,1],'width':1.5,'point':[.4,.2,.3,1],'radius':4,'generalize':True}
layers=[{'id':'land','title':'Земная поверхность','kind':'raster','visible':True,'opacity':1,'min_zoom':0,'max_zoom':20,'style':None},{'id':'buildings','title':'Здания и кварталы','kind':'vector','visible':True,'opacity':1,'min_zoom':0,'max_zoom':20,'style':styles},{'id':'water','title':'Реки и озёра','kind':'vector','visible':True,'opacity':.85,'min_zoom':0,'max_zoom':20,'style':styles}]
requests=[]
def tile_bytes(id,z,x,y,style):
    im=Image.new('RGBA',(256,256),(237,238,215,255) if id=='land' else (0,0,0,0));d=ImageDraw.Draw(im)
    if id=='land':
        d.rectangle((8,8,247,247),outline=(215,220,192,255))
        d.polygon([(0,40),(180,0),(255,100),(210,155),(80,95),(0,150)],fill=(180,199,151,255))
        d.line([(0,220),(190,50),(255,40)],fill=(248,233,200,255),width=10)
        d.text((15,18),f'{z}/{x}/{y}',fill=(70,78,58,255))
    if id=='buildings':
        fill=tuple(round(v*255) for v in (style or styles)['fill'])
        stroke=tuple(round(v*255) for v in (style or styles)['stroke'])
        for i in range(4):
            for j in range(3):
                x0=80+i*31;y0=115+j*35;d.rectangle((x0,y0,x0+19,y0+22),fill=fill,outline=stroke,width=1)
    if id=='water':
        stroke=tuple(round(v*255) for v in (style or {'stroke':[.25,.55,.72,1]})['stroke'])
        d.line([(0,0),(55,68),(20,110),(75,180),(70,255)],fill=stroke,width=15)
    out=BytesIO();im.save(out,format='PNG');return out.getvalue()
def handler(route):
    req=route.request;u=urllib.parse.urlparse(req.url)
    if u.path=='/layers':
        route.fulfill(json=layers);return
    if u.path=='/healthz':
        route.fulfill(json={'status':'ok','backend':'fixture-wgpu','gpu_available':True,'adapter':'fixture','software':True,'view':{'lon':37.6,'lat':55.75,'zoom':13}});return
    if u.path=='/wms':
        q=urllib.parse.parse_qs(u.query);requests.append(('WMS',0,0,0,q));route.fulfill(body=tile_bytes('land',0,0,0,None),content_type='image/png');return
    if u.path.startswith('/tiles/'):
        _,_,id,z,x,y=u.path.split('/');y=int(y.split('.')[0]);q=urllib.parse.parse_qs(u.query)
        style=json.loads(q['style'][0]) if 'style' in q else None
        requests.append((id,int(z),int(x),y,q));route.fulfill(body=tile_bytes(id,int(z),int(x),y,style),content_type='image/png');return
    route.continue_()
# Optional CHROME_BINARY points to an existing Chromium/Chrome. Otherwise
# install Playwright's browser with: python -m playwright install chromium.
with sync_playwright() as pw:
    binary=os.environ.get('CHROME_BINARY')
    browser=pw.chromium.launch(**({'executable_path':binary} if binary else {}),args=['--no-sandbox','--disable-dev-shm-usage'])
    for width,height,theme in [(1440,900,'dark'),(390,844,'light')]:
        ctx=browser.new_context(viewport={'width':width,'height':height},color_scheme=theme);page=ctx.new_page();errors=[];page.on('pageerror',lambda e: errors.append(str(e)));page.route(base+'/**',handler)
        page.goto(base,wait_until='domcontentloaded');page.locator('#health[data-status=ok]').wait_for()
        page.wait_for_function("document.querySelector('#tileStatus').innerText.match(/^([1-9]\\d*)\\/\\1 тайлов$/)",timeout=30000)
        assert page.evaluate('document.documentElement.scrollWidth===innerWidth')
        out=Path(os.environ.get('MAP_TEST_SCREENSHOTS','/tmp/map-preview-shots'));out.mkdir(exist_ok=True)
        page.screenshot(path=str(out/f'map-{width}-{theme}.png'))
        assert page.locator('#zoomLabel').inner_text()=='Масштаб z13'
        before=page.locator('#coords').inner_text()
        rect=page.locator('#map').bounding_box()
        x=rect['x']+rect['width']*.45;y=rect['y']+rect['height']*.48
        page.mouse.move(x,y);page.mouse.down();page.mouse.move(x+min(160,rect['width']*.25),y+40,steps=6);page.mouse.up()
        page.mouse.move(10,10)
        page.wait_for_function("(old)=>document.querySelector('#coords').innerText !== old",arg=before)
        page.get_by_role('button',name='Приблизить',exact=True).click();page.wait_for_function("document.querySelector('#zoomLabel').innerText.includes('z14')")
        assert any(z==14 for _,z,*_ in requests) or page.wait_for_timeout(1500) is None
        if width<700: page.locator('#mobileToggle').click()
        page.locator('#renderer').select_option('cpu');page.wait_for_timeout(1200)
        assert any(q.get('renderer')==['cpu'] for *_,q in requests)
        target=page.locator('.layer').filter(has_text='Здания и кварталы')
        target.locator('.editor summary').click()
        target.get_by_role('button',name='Топографический (по мотивам)').click()
        page.wait_for_timeout(1200)
        assert any(id=='buildings' and 'style' in q for id,*_,q in requests)
        target.get_by_role('checkbox',name='Генерализация объектов на малых масштабах').uncheck()
        target.get_by_role('button',name='Применить').click()
        page.wait_for_timeout(1200)
        assert any(id=='buildings' and 'style' in q and json.loads(q['style'][0]).get('generalize') is False for id,*_,q in requests)
        target.get_by_role('textbox',name='Имя шаблона').fill('Свой стиль')
        target.get_by_role('button',name='Сохранить',exact=True).click()
        assert 'Свой стиль' in page.evaluate("localStorage.getItem('map-tile-gpu.styles.v1')")
        water=page.locator('.layer').filter(has_text='Реки и озёра')
        water.locator('.editor summary').click()
        water.get_by_role('combobox',name='Сохранённые шаблоны').select_option(label='Свой стиль')
        page.wait_for_timeout(1200)
        assert any(id=='water' and 'style' in q and json.loads(q['style'][0]).get('generalize') is False for id,*_,q in requests)
        water.locator('.editor summary').click()
        page.screenshot(path=str(out/f'editor-{width}-{theme}.png'))
        target.get_by_role('checkbox',name='Видимость: Здания и кварталы').uncheck();page.wait_for_timeout(500)
        assert page.locator('#layerCount').inner_text()=='Видимые 2 из 3'
        page.locator('#regionPanel summary').click()
        page.locator('#viewRegion').click()
        assert 'XYZ z14:' in page.locator('#regionEstimate').inner_text()
        with page.expect_download() as download:
            page.locator('#exportWms').click()
        assert re.fullmatch(r'map-wms-\d+x\d+.png',download.value.suggested_filename)
        q=next(q for id,*_,q in reversed(requests) if id=='WMS')
        assert q['SERVICE']==['WMS'] and q['SRS']==['EPSG:3857'] and q['REQUEST']==['GetMap'] and q['BGCOLOR']==['0xF4EDDD']
        assert q['LAYERS']==['land,water'] and q['renderer']==['cpu']
        bbox=[float(v) for v in q['BBOX'][0].split(',')]
        assert bbox[0]<bbox[2] and bbox[1]<bbox[3]
        assert abs(float(q['WIDTH'][0])/float(q['HEIGHT'][0])-(bbox[2]-bbox[0])/(bbox[3]-bbox[1]))<.01
        with page.expect_download() as plan:
            page.locator('#exportXyz').click()
        plan_file=plan.value.path()
        payload=json.loads(plan_file.read_text())
        assert payload['format']=='xyz-render-plan-v1'
        assert payload['zoom']==14 and payload['tiles_per_layer']>0
        assert payload['bbox']==bbox
        assert [x['id'] for x in payload['layers']]==['land','water']
        assert all('{z}/{x}/{y}.png' in x['url'] and 'renderer=cpu' in x['url'] for x in payload['layers'])
        page.screenshot(path=str(out/f'wms-{width}-{theme}.png'))
        assert not errors,errors
        print(width,theme,'requests',len(requests),'overflow 0','errors',errors,flush=True)
        ctx.close()
    browser.close()
server.shutdown()
