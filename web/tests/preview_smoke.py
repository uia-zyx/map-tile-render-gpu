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
root=Path(__file__).resolve().parents[1]/"dist"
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

catalog={"sources":[{"id":"city","title":"Городская БД","tables":[{"id":"places","schema":"public","table":"places","geometry_column":"geom"}]}],"trees":[{"source_id":"city","table_id":"places","nodes":[{"kind":"group","id":"district","title":"Группа зданий","filter":{"op":"eq","column":"class","value":"house"},"children":[{"kind":"layer","layer_id":"buildings"}]}]}]}
def handler(route):
    req=route.request;u=urllib.parse.urlparse(req.url)
    if u.path=='/layers':
        route.fulfill(json=layers);return
    if u.path=='/healthz':
        route.fulfill(json={'status':'ok','backend':'fixture-wgpu','gpu_available':True,'adapter':'fixture','software':True,'style_features':{'labels':True,'dash':True,'casing':True,'symbol':True,'hatch':True},'view':{'lon':37.6,'lat':55.75,'zoom':13}});return
    if u.path=='/api/catalog':
        route.fulfill(json=catalog);return
    if u.path=='/api/catalog/city/places':
        route.fulfill(json={'id':'places','schema':'public','table':'places','geometry_column':'geom','geometry_type':'Polygon','srid':3857,'columns':[{'name':'class','pg_type':'text','kind':'text','nullable':False,'operators':['eq','ne','is_null','is_not_null']}]});return
    if u.path=='/api/catalog/city/places/query-preview':
        requests.append(('PREVIEW',0,0,0,req.post_data_json));route.fulfill(json={'sql':'SELECT * FROM public.places WHERE class = $1 LIMIT $2','parameters':[{'index':1,'type':'text'},{'index':2,'type':'bigint','role':'limit'}],'limit':100,'executed':False});return
    if u.path=='/ai/style/status':
        route.fulfill(json={'enabled':True,'feature_compiled':True,'max_description_chars':1000,'preview_only':True});return
    if u.path=='/ai/style/generate':
        requests.append(('AI',0,0,0,req.post_data_json));route.fulfill(json={'style':{**styles,'fill':[0.7,0.2,0.3,.8]},'preview_only':True});return
    if u.path=='/exports/xyz/capabilities':
        route.fulfill(json={'format':'zip','max_tiles':4096,'max_layers':16,'max_bytes':536870912,'max_seconds':300,'max_concurrent':1,'partial_manifest':True});return
    if u.path=='/exports/xyz/download':
        from zipfile import ZipFile
        q=urllib.parse.parse_qs(req.post_data or '')
        payload=json.loads(q['request'][0]);requests.append(('ZIP',0,0,0,payload))
        out=BytesIO()
        with ZipFile(out,'w') as archive:archive.writestr('manifest.json',json.dumps({'complete':True}))
        route.fulfill(body=out.getvalue(),content_type='application/zip',headers={'Content-Disposition':'attachment; filename="tiles.zip"'});return
    if u.path=='/wms':
        q=urllib.parse.parse_qs(u.query);requests.append(('WMS',0,0,0,q));route.fulfill(body=tile_bytes('land',0,0,0,None),content_type='image/png');return
    if u.path.startswith('/tiles/'):
        _,_,id,z,x,y=u.path.split('/');y=int(y.split('.')[0]);q=urllib.parse.parse_qs(u.query)
        style=json.loads(q['style'][0]) if 'style' in q else None
        requests.append((id,int(z),int(x),y,q));route.fulfill(body=tile_bytes(id,int(z),int(x),y,style),content_type='image/png');return
    route.continue_()

with sync_playwright() as pw:
    binary=os.environ.get('CHROME_BINARY')
    browser=pw.chromium.launch(**({'executable_path':binary} if binary else {}),args=['--no-sandbox','--disable-dev-shm-usage'])
    for width,height,theme in [(1440,900,'dark'),(390,844,'light')]:
        requests.clear()
        ctx=browser.new_context(viewport={'width':width,'height':height},color_scheme=theme);page=ctx.new_page();errors=[];page.on('pageerror',lambda e: errors.append(str(e)));ctx.route(base+'/**',handler)
        page.goto(base.rstrip('/')+'/studio',wait_until='domcontentloaded');page.locator('#health[data-status=ok]').wait_for()
        page.wait_for_function(r"document.querySelector('#tileStatus').innerText.includes('PNG') && /[1-9]\d* получено/.test(document.querySelector('#tileStatus').innerText)",timeout=30000)
        page.wait_for_timeout(700)
        page.wait_for_function("document.querySelector('#tileStatus').innerText.includes('PNG')",timeout=30000)
        assert page.evaluate('document.documentElement.scrollWidth===innerWidth')
        out=Path(os.environ.get('MAP_TEST_SCREENSHOTS','/tmp/map-react-shots'));out.mkdir(exist_ok=True)
        page.screenshot(path=str(out/f'map-{width}-{theme}.png'))
        assert page.locator('#zoomLabel').inner_text()=='z13'
        before=page.locator('#coords').inner_text()
        rect=page.locator('#map').bounding_box();x=rect['x']+rect['width']*.45;y=rect['y']+rect['height']*.48
        page.mouse.move(x,y);page.mouse.down();page.mouse.move(x+min(160,rect['width']*.25),y+40,steps=6);page.mouse.up()
        page.wait_for_function("(old)=>document.querySelector('#coords').innerText!==old",arg=before)
        page.get_by_role('button',name='Приблизить',exact=True).click();page.wait_for_function("document.querySelector('#zoomLabel').innerText==='z14'")
        if width<850:page.locator('#mobileToggle').click()
        # Real catalog hierarchy with inherited filter.
        page.get_by_text('Городская БД',exact=True).wait_for();page.get_by_text('Группа зданий',exact=True).wait_for()
        if width>=850:page.locator('#renderer').select_option('cpu')
        else:page.locator('.mobile-settings select').select_option('cpu')
        page.wait_for_timeout(500)
        assert any(q.get('renderer')==['cpu'] for *_,q in requests)
        page.locator('.layer-name').filter(has_text='Здания и кварталы').click()
        page.get_by_role('button',name='Топографический (по мотивам)').click()
        page.get_by_role('checkbox',name='Упрощение на малых масштабах').uncheck()
        page.get_by_role('button',name='Применить',exact=True).click()
        page.wait_for_timeout(700)
        assert any(id=='buildings' and 'style' in q and json.loads(q['style'][0]).get('generalize') is False for id,*_,q in requests)
        page.get_by_role('checkbox',name='Штриховая линия').check()
        page.get_by_role('checkbox',name='Штриховка полигона').check()
        page.get_by_role('checkbox',name='Внешняя обводка линии').check()
        page.get_by_role('combobox',name='Форма').select_option('diamond')
        page.get_by_role('combobox',name='Привязка').select_option('bottom')
        page.get_by_text('Подписи объектов',exact=True).click();page.get_by_role('checkbox',name='Показывать подписи').check()
        page.get_by_role('button',name='Применить',exact=True).click();page.wait_for_timeout(700)
        assert any(id=='buildings' and 'style' in q and json.loads(q['style'][0]).get('label',{}).get('field')=='name' and json.loads(q['style'][0]).get('dash')==[6,4] and json.loads(q['style'][0]).get('symbol',{}).get('shape')=='diamond' and json.loads(q['style'][0]).get('casing',{}).get('width')>=json.loads(q['style'][0])['width'] and json.loads(q['style'][0]).get('hatch',{}).get('angle')==45 for id,*_,q in requests)
        page.get_by_role('textbox',name='Имя шаблона').fill('Свой стиль');page.get_by_role('button',name='Сохранить',exact=True).click()
        assert 'Свой стиль' in page.evaluate("localStorage.getItem('map-tile-gpu.styles.v1')")
        page.get_by_text('AI · предложить стиль',exact=True).click()
        page.get_by_role('textbox',name='Описание стиля для AI').fill('Натуральные оттенки')
        start=len(requests);page.get_by_role('button',name='Предложить стиль',exact=True).click()
        page.get_by_text('Предложение, ещё не применено').wait_for()
        assert any(x[0]=='AI' and set(x[-1]['current_style'])=={'fill','stroke','point','width','radius','generalize'} for x in requests[start:])
        assert not any(id=='buildings' and 'style' in q and json.loads(q['style'][0]).get('fill')==[.7,.2,.3,.8] for id,*_,q in requests)
        page.get_by_role('button',name='Подставить в редактор').click()
        page.get_by_role('button',name='Применить',exact=True).click()
        page.wait_for_timeout(800)
        assert any(id=='buildings' and 'style' in q and json.loads(q['style'][0]).get('fill')==[.7,.2,.3,.8] and json.loads(q['style'][0]).get('symbol',{}).get('anchor')=='bottom' for id,*_,q in requests)
        page.screenshot(path=str(out/f'editor-{width}-{theme}.png'))
        page.get_by_text('Данные и фильтры',exact=True).click();page.get_by_role('combobox',name='Атрибут').wait_for()
        page.get_by_role('textbox',name='Значение').fill('house');page.get_by_role('button',name='Проверить фильтр').click();page.get_by_text('SQL · не выполнен',exact=True).wait_for()
        assert any(x[0]=='PREVIEW' for x in requests)
        if width<850:
            page.get_by_role('button',name='Закрыть инспектор').click();page.locator('#mobileToggle').click()
        page.get_by_role('checkbox',name='Видимость: Здания и кварталы').uncheck()
        assert page.locator('#layerCount').inner_text()=='Видимые 2 из 3'
        if width<850:
            page.get_by_role('button',name='Закрыть слои').click();page.get_by_role('button',name='Экспорт',exact=True).click()
        else:page.get_by_role('tab',name='Экспорт').click()
        page.locator('#selectRegion').click()
        rect=page.locator('#map').bounding_box();x=rect['x']+rect['width']*.28;y=rect['y']+rect['height']*.28
        page.mouse.move(x,y);page.mouse.down();page.mouse.move(x+rect['width']*.38,y+rect['height']*.35,steps=6);page.mouse.up()
        page.wait_for_function("document.querySelector('#regionEstimate')?.innerText.includes('PNG тайлов')")
        page.locator('#viewRegion').click()
        page.locator('#exportWms').wait_for()
        with page.expect_download() as download:page.locator('#exportWms').click()
        assert re.fullmatch(r'map-wms-\d+x\d+.png',download.value.suggested_filename)
        q=next(q for id,*_,q in reversed(requests) if id=='WMS')
        assert q['SERVICE']==['WMS'] and q['SRS']==['EPSG:3857'] and q['LAYERS']==['land,water'] and q['renderer']==['cpu']
        with page.expect_download() as plan:page.locator('#exportXyz').click()
        payload=json.loads(plan.value.path().read_text());assert payload['format']=='xyz-render-plan-v1' and payload['zoom']==14 and [x['id'] for x in payload['layers']]==['land','water']
        page.get_by_role('button',name='Скачать ZIP с PNG').click();page.wait_for_timeout(1000)
        assert any(id=='ZIP' and payload['renderer']=='cpu' and [l['id'] for l in payload['layers']]==['land','water'] for id,*_,payload in requests)
        page.screenshot(path=str(out/f'export-{width}-{theme}.png'))
        assert page.evaluate('document.documentElement.scrollWidth===innerWidth')
        assert not errors,errors
        print(width,theme,'requests',len(requests),'overflow 0','errors',errors,flush=True)
        ctx.close()
    browser.close()
server.shutdown()
