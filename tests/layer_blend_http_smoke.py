"""Actual local synthetic fixture raster + DEM + GeoJSON, generic server blending and cache.
Usage: python tests/layer_blend_http_smoke.py path/to/map-tile-render-gpu.
With MAP_BLEND_SCREENSHOT_DIR optionally write an actual contact sheet.
"""
import contextlib, io, json, math, os, pathlib, shutil, socket, subprocess, sys
import tempfile, time, urllib.error, urllib.parse, urllib.request, zipfile
from PIL import Image, ImageChops, ImageDraw

binary = pathlib.Path(sys.argv[1]).resolve()
data = pathlib.Path(__file__).resolve().parents[1] / 'tests/fixtures/regional/data'
z = 15
n = 2 ** z
x = int((37.62 + 180) / 360 * n)
y = int((1 - math.asinh(math.tan(math.radians(54.19))) / math.pi) / 2 * n)
origin = 20037508.342789244
span = 2 * origin / n
west, north = -origin + x * span, origin - y * span
ids = ['relief', 'shade', 'contours']
original_modes = ['normal', 'multiply', 'screen', 'overlay', 'soft-light', 'darken', 'lighten']
new_modes = ['color-dodge','color-burn','hard-light','difference','exclusion','hue','saturation','color','luminosity']
modes = new_modes+original_modes

def request(base, path, method='GET', body=None):
    req = urllib.request.Request(base + path, method=method,
        data=None if body is None else json.dumps(body).encode(),
        headers={'Content-Type':'application/json'})
    try:
        with urllib.request.urlopen(req, timeout=90) as r:
            return r.status, r.headers, r.read()
    except urllib.error.HTTPError as e:
        return e.code, e.headers, e.read()

def ok(base, path, method='GET', body=None):
    status, headers, raw = request(base,path,method,body)
    assert status == 200, (path,status,raw[:200])
    return headers,raw

def img(raw):
    return Image.open(io.BytesIO(raw)).convert('RGBA')

def scoped(slug):
    return '/api/projects/' + slug

def snapshot(base,slug):
    return json.loads(ok(base, scoped(slug))[1])['active']

def tile(base, prefix, id, col=x):
    return img(ok(base, f'{prefix}/tiles/{id}/{z}/{col}/{y}.png?renderer=cpu')[1])

def comp(base,prefix,expect_cache=None,col=x):
    h,raw=ok(base,f'{prefix}/composite/{z}/{col}/{y}.png?layers={",".join(ids)}&priorities=0,1,2&renderer=cpu')
    if expect_cache:
        assert h['X-Map-Cache']==expect_cache,(expect_cache,h['X-Map-Cache'])
    return img(raw)

def aligned_wms(base,prefix,shared=False,col=x):
    w=-origin+col*span
    q=dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',
        BBOX=f'{w},{north-span},{w+span},{north}', WIDTH=256,HEIGHT=256,
        LAYERS=','.join(ids),STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu')
    if shared:
        q.update(DECLUTTER='shared',BUFFER=4,PRIORITIES='0,1,2')
    return img(ok(base,prefix+'/wms?'+urllib.parse.urlencode(q))[1])

def b(mode,cb,cs):
    if mode=='normal':return cs
    if mode=='multiply':return cb*cs
    if mode=='screen':return cb+cs-cb*cs
    if mode=='overlay':return 2*cb*cs if cb<=.5 else 1-2*(1-cb)*(1-cs)
    if mode=='soft-light':
        if cs<=.5:return cb-(1-2*cs)*cb*(1-cb)
        d=((16*cb-12)*cb+4)*cb if cb<=.25 else math.sqrt(cb)
        return cb+(2*cs-1)*(d-cb)
    if mode=='darken':return min(cb,cs)
    if mode=='lighten':return max(cb,cs)
    if mode=='color-dodge':return 0 if cb==0 else 1 if cs==1 else min(1,cb/(1-cs))
    if mode=='color-burn':return 1 if cb==1 else 0 if cs==0 else 1-min(1,(1-cb)/cs)
    if mode=='hard-light':return 2*cb*cs if cs<=.5 else 1-2*(1-cb)*(1-cs)
    if mode=='difference':return abs(cb-cs)
    if mode=='exclusion':return cb+cs-2*cb*cs
    raise AssertionError(mode)

def mixed_rgb(mode, cb, cs):
    def lum(c):return sum(x*w for x,w in zip(c,(.3,.59,.11)))
    def saturation(c):return max(c)-min(c)
    def with_lum(c,target):
        x=[v+target-lum(c) for v in c]; l=lum(x); lo,hi=min(x),max(x)
        if lo<0:x=[l+(v-l)*l/(l-lo) for v in x]
        if hi>1:x=[l+(v-l)*(1-l)/(hi-l) for v in x]
        return x
    def with_sat(c,target):
        lo,mid,hi=sorted(range(3),key=lambda i:c[i]); x=[0.,0.,0.]
        if c[hi]>c[lo]:x[mid]=(c[mid]-c[lo])*target/(c[hi]-c[lo]);x[hi]=target
        return x
    if mode=='hue':return with_lum(with_sat(cs,saturation(cb)),lum(cb))
    if mode=='saturation':return with_lum(with_sat(cb,saturation(cs)),lum(cb))
    if mode=='color':return with_lum(cs,lum(cb))
    if mode=='luminosity':return with_lum(cb,lum(cs))
    return [b(mode,d,s) for d,s in zip(cb,cs)]

def pixel(dst,src,opacity,mode):
    sa,da=src[3]/255*opacity,dst[3]/255
    a=sa+da*(1-sa)
    if a==0:return (0,0,0,0)
    out=[]
    backdrop=tuple(d/255 for d in dst[:3]); source=tuple(s/255 for s in src[:3])
    mixed=mixed_rgb(mode,backdrop,source)
    for cb,cs,overlap in zip(backdrop,source,mixed):
        v=((1-sa)*da*cb+(1-da)*sa*cs+da*sa*overlap)/a
        out.append(math.floor(max(0,min(1,v))*255+.5))
    return (*out,math.floor(a*255+.5))

def reference(a,s,v,mode,contour_mode="overlay"):
    out=Image.new('RGBA',a.size)
    out.putdata([pixel(pixel(d,r,.73,mode),c,.68,contour_mode) for d,r,c in zip(a.getdata(),s.getdata(),v.getdata())])
    return out

def equal_alpha(a,b,tolerance=0):
    assert a.size==b.size
    worst=0
    for px,py in zip(a.getdata(),b.getdata()):
        if not px[3] and not py[3]:continue
        worst=max(worst,max(abs(m-n) for m,n in zip(px,py)))
    assert worst<=tolerance,worst

@contextlib.contextmanager
def server(root):
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    base=f'http://127.0.0.1:{port}'
    env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') and 'OPENAI' not in k}
    env.update(MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_AI_ENABLE='0',
        MAP_CONFIG=str(root/'config.json'),MAP_PROJECTS_DIR=str(root/'projects'))
    if dist:=os.getenv('MAP_BLEND_WEB_DIST'):
        env['MAP_WEB_DIST']=str(pathlib.Path(dist).resolve())
    proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(140):
            if proc.poll() is not None:raise AssertionError('renderer exited')
            try:
                health=json.loads(ok(base,'/healthz')[1])
                assert health['style_features']['layer_blend']
                assert set(health['style_features']['blend_modes'])==set(modes) and len(health['style_features']['blend_modes'])==16
                break
            except OSError:time.sleep(.15)
        else:raise AssertionError('startup timeout')
        yield base
    finally:
        proc.terminate()
        try:proc.wait(timeout=10)
        except subprocess.TimeoutExpired:proc.kill();proc.wait()

with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d)
    for name in ['test-relief.tif','test-dem.tif','test-contours.geojson']:
        shutil.copyfile(data/name,root/name)
    style={'fill':[0,0,0,0],'stroke':[.85,.32,.18,1],'width':2.0,
        'point':[0,0,0,0],'radius':0,'generalize':False}
    layers=[
      {'id':'relief','kind':'raster','title':'Цветной рельеф','path':'test-relief.tif'},
      {'id':'shade','kind':'hillshade','title':'Отмывка','path':'test-dem.tif','opacity':.73},
      {'id':'contours','kind':'geojson','title':'Изолинии','path':'test-contours.geojson',
       'style':style,'opacity':.68,'blend_mode':'overlay'},
    ]
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers,'view':{'lon':37.62,'lat':54.19,'zoom':z}}))
    results={}
    with server(root) as base:
        a,s,v=(tile(base,'',id) for id in ids)
        assert a.getchannel('A').getbbox() and s.getchannel('A').getbbox() and v.getchannel('A').getbbox()
        baseline=comp(base,'','MISS');equal_alpha(baseline,reference(a,s,v,'normal'),1)
        for slug in ['a','b']:
            ok(base,scoped(slug),'POST',{'title':slug,'clone_configured':True})
        untouched=comp(base,scoped('b'),'MISS')
        equal_alpha(untouched,baseline)
        for mode in modes:
            # The original in-memory PNG TTL is 30s. The expanded independent
            # pixel oracle can take longer than that over sixteen modes. Prime
            # B immediately before each A edit and require an actual HIT both
            # before and after the edit, not a stale entry from a prior mode.
            equal_alpha(comp(base,scoped('b')),untouched)
            equal_alpha(comp(base,scoped('b'),'HIT'),untouched)
            draft=snapshot(base,'a')
            draft['nodes'][1]['blend_mode']=mode
            ok(base,scoped('a'),'PUT',draft)
            assert json.loads(ok(base,scoped('a')+'/layers')[1])[1]['blend_mode']==mode
            out=comp(base,scoped('a'),'MISS')
            equal_alpha(comp(base,scoped('a'),'HIT'),out)
            # Changing a mode changes only scoped composition; not the source
            # tile or other project's identity/cache.
            equal_alpha(tile(base,scoped('a'),'shade'),s)
            equal_alpha(comp(base,scoped('b'),'HIT'),untouched)
            equal_alpha(out,reference(a,s,v,mode),1)
            results[mode]=out
        # Preserve the old seven-mode non-aliasing guarantee. The DEM is
        # grayscale, so its hue/saturation/color outcomes may legitimately
        # coincide; independently test all new modes against a colored vector.
        assert len({results[m].tobytes() for m in original_modes})==len(original_modes)
        for mode in new_modes:
            draft=snapshot(base,'a');draft['nodes'][1]['blend_mode']='normal';draft['nodes'][2]['blend_mode']=mode
            ok(base,scoped('a'),'PUT',draft)
            out=comp(base,scoped('a'),'MISS');equal_alpha(out,reference(a,s,v,'normal',mode),1)
            equal_alpha(comp(base,scoped('a'),'HIT'),out)
            for shared in (False,True):equal_alpha(aligned_wms(base,scoped('a'),shared),out)
        draft=snapshot(base,'a');draft['nodes'][1]['blend_mode']='lighten';draft['nodes'][2]['blend_mode']='overlay'
        ok(base,scoped('a'),'PUT',draft);equal_alpha(comp(base,scoped('a'),'MISS'),results['lighten'])
        # Native aligned WMS, with and without shared labels, and shared ZIP
        # must all match actual composed XYZ after saved blend changes.
        p=scoped('a')
        # A draft changes only this response, never the active snapshot or its PNG cache.
        path=f'{p}/composite/{z}/{x}/{y}.png'
        edits={'layers':[{'id':'relief'},{'id':'shade','blend_mode':'multiply'},{'id':'contours'}],
               'priorities':[0,1,2], 'buffer':4,'renderer':'cpu'}
        for _ in range(2):
            h,raw=ok(base,path,'POST',edits)
            assert h['X-Map-Cache']=='MISS' and h['Cache-Control']=='no-store'
            equal_alpha(img(raw),results['multiply'])
        assert snapshot(base,'a')['nodes'][1]['blend_mode']=='lighten'
        equal_alpha(comp(base,p,'HIT'),results['lighten'])
        edits['layers'][1]['blend_mode']='made-up'
        assert request(base,path,'POST',edits)[0] in (400,422)
        for shared in (False,True):
            equal_alpha(aligned_wms(base,p,shared),results['lighten'])
        adjacent=comp(base,p,col=x+1)
        req={'zoom':z,'tile_range':{'x_min':x,'x_max':x+1,'y_min':y,'y_max':y},
            'renderer':'cpu','layers':[{'id':i} for i in ids],
            'shared_declutter':{'buffer':4,'priorities':[0,1,2]}}
        raw=ok(base,p+'/exports/xyz','POST',req)[1]
        with zipfile.ZipFile(io.BytesIO(raw)) as archive:
            assert archive.testzip() is None
            manifest=json.loads(archive.read('manifest.json'))
            assert manifest['complete'] and [i['blend_mode'] for i in manifest['layers']]==['normal','lighten','overlay']
            equal_alpha(img(archive.read(f'composite/{z}/{x}/{y}.png')),results['lighten'])
            equal_alpha(img(archive.read(f'composite/{z}/{x+1}/{y}.png')),adjacent)
        draft=snapshot(base,'a')
        draft['nodes'][1]['blend_mode']='made-up'
        assert request(base,p,'PUT',draft)[0] in (400,422)
        equal_alpha(comp(base,p,'HIT'),results['lighten'])
    with server(root) as base:
        equal_alpha(comp(base,scoped('a'),'MISS'),results['lighten'])
        equal_alpha(comp(base,scoped('b'),'MISS'),untouched)
        if os.getenv('MAP_BLEND_WEB_DIST'):
            from playwright.sync_api import sync_playwright
            shots=pathlib.Path(os.getenv('MAP_BLEND_SCREENSHOT_DIR') or root/'shots')
            shots.mkdir(parents=True,exist_ok=True)
            errors=[]
            with sync_playwright() as pw:
                browser=pw.chromium.launch(executable_path=os.environ.get('MAP_BROWSER_EXECUTABLE'),args=['--no-sandbox','--disable-dev-shm-usage'])
                page=browser.new_page(viewport={'width':1366,'height':850})
                page.set_default_timeout(60000)
                page.on('pageerror',lambda e: errors.append(str(e)))
                page.goto(base+'/?project=a&lang=ru')
                page.locator('#health[data-status=ok]').wait_for(state='attached')
                page.locator('.layer-name').filter(has_text='Отмывка').click()
                summary=page.locator('.compact-inspector-section.composition-options > summary')
                summary.wait_for(state='visible')
                assert not summary.locator('..').evaluate('(e)=>e.open')
                summary.click()
                control=page.get_by_label('Режим смешивания',exact=True)
                control.wait_for(state='visible')
                assert control.is_visible()
                assert control.input_value()=='lighten'
                assert control.locator('option').count()==16
                with page.expect_response(lambda r:r.request.method=='POST' and '/composite/' in r.url and r.status==200 and any(v.get('id')=='shade' and v.get('blend_mode')=='color-dodge' for v in json.loads(r.request.post_data or '{}').get('layers',[])),timeout=90000) as preview:
                    control.select_option('color-dodge')
                assert preview.value.headers.get('x-map-cache')=='MISS'
                assert snapshot(base,'a')['nodes'][1]['blend_mode']=='lighten'
                page.get_by_role('button',name='Сохранить настройки проекта',exact=True).click()
                page.get_by_text('Настройки сохранены в проекте.',exact=False).wait_for()
                assert snapshot(base,'a')['nodes'][1]['blend_mode']=='color-dodge'
                page.wait_for_function("document.querySelector('#tileStatus')?.innerText.includes('PNG') && /[1-9]\\d* получено/.test(document.querySelector('#tileStatus').innerText)")
                assert page.evaluate('document.documentElement.scrollWidth===innerWidth')
                page.screenshot(path=str(shots/'layer-blend-desktop.png'))
                page.close()
                page=browser.new_page(viewport={'width':390,'height':844},is_mobile=True,has_touch=True)
                page.set_default_timeout(60000)
                page.on('pageerror',lambda e:errors.append(str(e)))
                page.goto(base+'/?project=a&lang=ru')
                page.locator('#health[data-status=ok]').wait_for(state='attached')
                page.locator('#mobileToggle').click()
                page.locator('.layer-name').filter(has_text='Отмывка').click()
                summary=page.locator('.compact-inspector-section.composition-options > summary')
                summary.wait_for(state='visible')
                assert not summary.locator('..').evaluate('(e)=>e.open')
                summary.click()
                control=page.get_by_label('Режим смешивания',exact=True)
                control.wait_for(state='visible')
                assert control.is_visible()
                assert control.input_value()=='color-dodge'
                assert page.evaluate('document.documentElement.scrollWidth===innerWidth')
                page.screenshot(path=str(shots/'layer-blend-mobile.png'))
                browser.close()
            assert not errors,errors
    if dest:=os.getenv('MAP_BLEND_SCREENSHOT_DIR'):
        dest=pathlib.Path(dest);dest.mkdir(parents=True,exist_ok=True)
        sheet=Image.new('RGB',(4*270,((len(results)+3)//4)*290+45),'#f5f7fa')
        draw=ImageDraw.Draw(sheet)
        for i,(mode,image) in enumerate(results.items()):
            left,top=(i%4)*270,(i//4)*290
            canvas=Image.new('RGBA',image.size,'white');canvas.alpha_composite(image)
            sheet.paste(canvas.convert('RGB'),(left+7,top+7))
            draw.text((left+7,top+267),mode,fill='black')
        draw.text((7,((len(results)+3)//4)*290+7),'synthetic fixture RGB relief + DEM + contours — actual server rendered z15 tiles',fill='black')
        sheet.save(dest/'synthetic-layer-blends.png')
print('PASS: actual mixed synthetic fixture source pixels; sixteen typed W3C blend modes; alpha; scoped activation/cache isolation; WMS/ZIP parity; restart')
