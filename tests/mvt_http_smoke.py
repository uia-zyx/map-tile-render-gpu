"""Actual geometry-only MVT HTTP fixture. Requires GDAL MVT driver.
Run: python tests/mvt_http_smoke.py target/debug/map-tile-render-gpu
"""
import contextlib,json,math,os,pathlib,socket,subprocess,sys,tempfile,time
import urllib.error,urllib.request

binary=pathlib.Path(sys.argv[1]).resolve(); z=2;x=2;y=1;n=2**z
path=f'/mvt/basic/{z}/{x}/{y}.pbf'
def coords(px,py):return [(x+px/256)/n*360-180, math.degrees(math.atan(math.sinh(math.pi*(1-2*(y+py/256)/n))))]
def feat(kind,coordinates,category='shown'):
    return {'type':'Feature','id':123,'properties':{'category':category,'private':'SECRET_NEVER_PUBLIC'},'geometry':{'type':kind,'coordinates':coordinates}}
def config(root):
    features=[
        feat('Point',coords(50,50)),
        feat('LineString',[coords(-10,80),coords(265,80)]),
        feat('Polygon',[[coords(*p) for p in ring] for ring in [[(-10,100),(240,100),(240,250),(-10,250),(-10,100)],[(20,130),(100,130),(100,200),(20,200),(20,130)]]]),
        feat('Point',coords(180,30),'hidden'),
    ]
    (root/'data.geojson').write_text(json.dumps({'type':'FeatureCollection','features':features}))
    style={'generalize':False,'feature_zoom':{'field':'category','default_range':[0,22],'categories':{'hidden':[5,5]}}}
    # Independent mask config references the basic vector source, but this
    # advanced layer must never expose unmasked raw MVT.
    mask={**style,'spatial_mask':{'sources':[{'layer_id':'basic'}],'inside_stroke':[1,1,1,1]}}
    base={'kind':'geojson','path':'data.geojson','min_zoom':1,'max_zoom':5}
    layers=[
      {**base,'id':'basic','title':'Basic','style':style},
      {**base,'id':'masked','title':'Masked','style':mask},
      {**base,'id':'hidden','title':'Hidden','style':style,'visible':False},
      {**base,'id':'transparent','title':'Transparent','style':style,'opacity':0},
      {**base,'id':'blend','title':'Blend','style':style,'blend_mode':'multiply'},
      {**base,'id':'labels','title':'Labels','style':{**style,'label':{'field':'category'}}},
    ]
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers}))

def request(base,path,body=None,method=None):
    req=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),headers={'Content-Type':'application/json'},method=method)
    try:
        with urllib.request.urlopen(req,timeout=80) as r:return r.status,r.headers,r.read()
    except urllib.error.HTTPError as e:return e.code,e.headers,e.read()
def ok(base,path,body=None,method=None):
    c,h,b=request(base,path,body,method);assert c==200,(path,c,b[:300]);return h,b
@contextlib.contextmanager
def serve(root,enabled,dist=None):
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') and 'OPENAI' not in k}
    env.update(MAP_CONFIG=str(root/'config.json'),MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_AI_ENABLE='0',MAP_MVT_ENABLE='1' if enabled else '0',MAP_PROJECTS_DIR=str(root/'projects'))
    if dist:env['MAP_WEB_DIST']=str(dist)
    with (root/'server.log').open('wb') as log:
        proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(150):
                assert proc.poll() is None,(root/'server.log').read_text()
                try:
                    if request(base,'/healthz')[0]==200:break
                except OSError:pass
                time.sleep(.15)
            else:raise AssertionError('server timeout')
            yield base
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()

# Decoding independent of server validator: inspect actual protobuf fields and
# geometry command coordinates, winding and preserved buffer.
def var(b,i):
    v=s=0
    while True:
        t=b[i];i+=1;v|=(t&127)<<s;s+=7
        if t<128:return v,i
def fields(b):
    i=0
    while i<len(b):
        tag,i=var(b,i);w=tag&7
        if w==0:v,i=var(b,i)
        elif w==2:l,i=var(b,i);v=b[i:i+l];i+=l
        else:raise AssertionError((tag,w))
        yield tag>>3,v
    assert i==len(b)
def paths(commands):
    values=[];i=0
    while i<len(commands):v,i=var(commands,i);values.append(v)
    i=cx=cy=0;out=[]
    while i<len(values):
        code=values[i]&7;k=values[i]>>3;i+=1
        if code in [1,2]:
            if code==1:out.append([])
            for _ in range(k):
                dx,dy=values[i:i+2];i+=2;cx+=(dx>>1)^-(dx&1);cy+=(dy>>1)^-(dy&1)
                out[-1].append((cx,cy))
        elif code==7:assert k==1;out[-1].append(out[-1][0])
        else:raise AssertionError((code,k))
    return out
def decode(raw):
    layer_fields=list(fields(raw));assert len(layer_fields)==1 and layer_fields[0][0]==3
    layer=list(fields(layer_fields[0][1]));assert all(t in [1,2,5,15] for t,v in layer)
    assert (1,b'data') in layer and (15,2) in layer and (5,4096) in layer
    out=[]
    for _,feature in [f for f in layer if f[0]==2]:
        parsed=dict(fields(feature));assert set(parsed)=={3,4},parsed # no raw attrs/IDs
        out.append((parsed[3],paths(parsed[4])))
    return out
def area(p):return sum(x*b-y*a for (x,y),(a,b) in zip(p,p[1:]))
with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d);config(root)
    with serve(root,False) as b:
        assert json.loads(ok(b,'/healthz')[1])['style_features']['vector_mvt'] is False
        assert request(b,path)[0]==403
    with serve(root,True) as b:
        assert json.loads(ok(b,'/healthz')[1])['style_features']['vector_mvt'] is True
        eligible={l['id']:l['mvt_eligible'] for l in json.loads(ok(b,'/layers')[1])}
        assert eligible=={'basic':True,'masked':False,'hidden':False,'transparent':False,'labels':False,'blend':False},eligible
        h,raw=ok(b,path);assert h['Content-Type']=='application/vnd.mapbox-vector-tile' and h['Cache-Control']=='no-store'
        assert b'SECRET_NEVER_PUBLIC' not in raw
        decoded=decode(raw);assert sorted(kind for kind,_ in decoded)==[1,2,3],decoded
        line=next(p[0] for kind,p in decoded if kind==2)
        assert min(a for a,_ in line)<0 and max(a for a,_ in line)>4096
        polygon=next(p for kind,p in decoded if kind==3)
        assert len(polygon)==2 and area(polygon[0])>0 and area(polygon[1])<0,polygon
        assert all(-1024<=a<=5120 and -1024<=b<=5120 for _,p in decoded for ring in p for a,b in ring)
        file=root/'standalone.pbf';file.write_bytes(raw)
        output=subprocess.check_output(['ogrinfo','-al','-geom=YES','-oo',f'X={x}','-oo',f'Y={y}','-oo',f'Z={z}','-oo','CLIP=NO',str(file)],text=True)
        assert 'Feature Count: 3' in output and 'POINT (' in output and 'LINESTRING (' in output and 'POLYGON (' in output
        for id in ['masked','hidden','transparent','labels','blend']:
            assert request(b,f'/mvt/{id}/{z}/{x}/{y}.pbf')[0]==400
        assert request(b,f'/mvt/unknown/{z}/{x}/{y}.pbf')[0]==404
        assert request(b,f'/mvt/basic/{z}/{x}/{y}.png')[0]==400
        assert request(b,'/mvt/basic/2/4/1.pbf')[0]==400
        assert ok(b,'/mvt/basic/0/0/0.pbf')[1]==b''
        prefix='/api/projects/mvt-check'
        active=json.loads(ok(b,prefix,{'title':'Scoped MVT'})[1])['active']
        assert ok(b,prefix+path)[1]==raw
        active['nodes'][0]['style']['feature_zoom']['categories']['hidden']=[1,5]
        ok(b,prefix,active,'PUT')
        assert len(decode(ok(b,prefix+path)[1]))==4
        assert ok(b,path)[1]==raw
        # The effective scale interval hides geometry before cached source reads or encoding.
        denom=40075016.685578488/(256*(2**z)*0.00028)
        active['nodes'][0]['max_scale_denominator']=denom/2
        ok(b,prefix,active,'PUT')
        assert ok(b,prefix+path)[1]==b''
        assert ok(b,path)[1]==raw
        active['nodes'][0]['max_scale_denominator']=denom
        ok(b,prefix,active,'PUT')
        assert len(decode(ok(b,prefix+path)[1]))==4
        # The source mask, hidden geometry and other project scopes remain
        # inaccessible even with opt-in MVT.
        assert request(b,'/api/projects/absent'+path)[0]==404
        assert request(b,prefix+f'/mvt/masked/{z}/{x}/{y}.pbf')[0]==400
        print('MVT opt-in, actual GDAL + independent decoder, winding/holes/buffer, no attrs/IDs, visibility/caps/scope PASS')

# Optional built browser proof for the actual external JSON button. This is not
# an in-app MVT renderer test: the map itself must remain layered server PNG.
if len(sys.argv)>2:
    from playwright.sync_api import sync_playwright
    dist=pathlib.Path(sys.argv[2]).resolve()
    with tempfile.TemporaryDirectory() as d:
        root=pathlib.Path(d);config(root)
        with serve(root,True,dist) as b, sync_playwright() as pw:
            browser=pw.chromium.launch(executable_path=os.environ.get('MAP_BROWSER_EXECUTABLE','/usr/bin/chromium'),args=['--no-sandbox','--disable-dev-shm-usage'])
            page=browser.new_page(viewport={'width':1280,'height':800},accept_downloads=True)
            page.add_init_script("""(()=>{window.capturedStyle=null;const create=URL.createObjectURL.bind(URL);URL.createObjectURL=(blob)=>{const u=create(blob);if(blob.type==='application/json')blob.text().then(x=>window.capturedStyle=x);return u}})()""")
            errors=[];requests=[]
            page.on('pageerror',lambda e: errors.append(str(e)))
            page.on('request',lambda r:requests.append(r.url))
            page.goto(b+'/',wait_until='domcontentloaded')
            page.get_by_label('Режим карты').select_option('layers')
            download=page.get_by_role('button',name='Скачать MVT + PNG JSON')
            download.wait_for(timeout=30000)
            assert download.is_disabled(), 'non-normal blend must prevent inaccurate MVT JSON'
            page.get_by_label('Видимость: Blend').uncheck()
            download.wait_for();assert download.is_enabled()
            with page.expect_download() as save:download.click()
            assert save.value.suggested_filename=='maplibre-mvt-style.json'
            page.wait_for_function('window.capturedStyle!==null')
            raw=page.evaluate('window.capturedStyle');style=json.loads(raw)
            status=save.value.failure()
            if status is None:assert pathlib.Path(save.value.path()).read_text()==raw
            elif status!='canceled' or os.environ.get('MAP_BROWSER_ALLOW_DOWNLOAD_CAPTURE')!='1':raise AssertionError(status)
            assert style['sources']['basic']['type']=='vector'
            assert style['sources']['basic']['tiles']==[b+'/mvt/basic/{z}/{x}/{y}.pbf']
            assert style['sources']['masked']['type']=='raster' and style['sources']['labels']['type']=='raster'
            assert 'blend' not in style['sources'] and 'hidden' not in style['sources']
            assert any('/tiles/' in u for u in requests) and not any('/mvt/' in u for u in requests)
            assert not errors,errors
            browser.close()
            print('Actual built UI MVT external JSON Blob, blend gate, vector/PNG source mix, layered PNG only PASS; browser download artifact',status or 'verified')
