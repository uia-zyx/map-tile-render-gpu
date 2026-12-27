"""Real loopback server smoke for optional shared point/label arrangement.
No external data; adjacent CPU XYZ, aligned WMS, shared ZIP and project scope.
"""
import contextlib, io, json, math, os, pathlib, socket, subprocess, sys, tempfile, time
import urllib.error, urllib.request, urllib.parse, zipfile
import xml.etree.ElementTree as ET
from PIL import Image

binary=pathlib.Path(sys.argv[1]).resolve()
O=20037508.342789244

def call(base,path,method='GET',body=None):
    req=urllib.request.Request(base+path,method=method,data=json.dumps(body).encode() if body is not None else None,headers={'Content-Type':'application/json'})
    try:
        with urllib.request.urlopen(req,timeout=65) as result:return result.status,result.headers,result.read()
    except urllib.error.HTTPError as error:return error.code,error.headers,error.read()
def ok(base,path,method='GET',body=None):
    status,headers,raw=call(base,path,method,body)
    assert status==200,(path,status,raw[:200]);return headers,raw
def rgba(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
def same(a,b):
    assert a.size==b.size
    assert all(x==y or (not x[3] and not y[3]) for x,y in zip(a.getdata(),b.getdata()))
def point(color):
    return {'fill':[0,0,0,0],'stroke':[0,0,0,0],'width':0,'point':color,'radius':8,'generalize':False,'label':{'field':'name','priority_field':'importance','color':color,'halo':[0,0,0,0],'halo_width':0,'placement':'point','size':14}}
def feature(name,rank,geom):return {'type':'Feature','properties':{'name':name,'importance':rank},'geometry':geom}
def collection(*features):return {'type':'FeatureCollection','features':list(features)}
def make(root):
    for id,name,rank in [('low','LOW',99),('high','HIGH',1)]:
        (root/(id+'.geojson')).write_text(json.dumps(collection(feature(name,rank,{'type':'Point','coordinates':[0,-12]}))))
    (root/'line.geojson').write_text(json.dumps(collection(feature('Road',1,{'type':'LineString','coordinates':[[-10,-20],[10,-20]]}))))
    (root/'empty.geojson').write_text(json.dumps(collection()))
    layers=[
      {'id':'low','kind':'geojson','title':'Low','path':'low.geojson','style':point([1,0,0,1])},
      {'id':'high','kind':'geojson','title':'High','path':'high.geojson','style':point([0,0,1,1])},
      {'id':'line','kind':'geojson','title':'Line','path':'line.geojson','style':{'stroke':[0,1,0,1],'width':3,'generalize':False}},
      {'id':'underlay','kind':'geojson','title':'Underlay','path':'line.geojson','style':{'stroke':[1,.5,0,1],'width':6,'generalize':False}},
      {'id':'above','kind':'geojson','title':'Above','path':'line.geojson','style':{'stroke':[.8,0,.8,1],'width':2,'generalize':False}},
    ]
    for i in range(25):
        style={'stroke':[0,0,0,0],'width':0,'generalize':False}
        if i==0:style['label']={'field':'name','min_zoom':2}
        layers.append({'id':f'base-{i:02}','kind':'geojson','title':f'Base {i}','path':'line.geojson','style':style})
    layers.extend([
      {'id':'empty','kind':'geojson','title':'Empty overlay','path':'empty.geojson','style':point([1,0,0,1])},
      {'id':'outside-zoom','kind':'geojson','title':'Inactive overlay','path':'high.geojson','min_zoom':2,'style':point([1,0,0,1])},
    ])
    layers.extend({'id':f'extra-{i}','kind':'geojson','title':f'Extra {i}','path':'high.geojson','style':point([1,0,0,1])} for i in range(16))
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers}))
@contextlib.contextmanager
def server(root,cpu_threads=None):
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') and 'OPENAI' not in k}
    env.update(MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_AI_ENABLE='0',MAP_CONFIG=str(root/'config.json'),MAP_PROJECTS_DIR=str(root/'projects'))
    if cpu_threads is not None:env['MAP_CPU_THREADS']=str(cpu_threads)
    proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(120):
            if proc.poll() is not None:raise AssertionError('renderer exited')
            try:
                health=json.loads(ok(base,'/healthz')[1]);break
            except OSError:time.sleep(.15)
        else:raise AssertionError('startup timeout')
        assert health['style_features']['shared_overlap'];yield base
    finally:
        proc.terminate()
        try:proc.wait(timeout=10)
        except subprocess.TimeoutExpired:proc.kill();proc.wait()
def comp(base,prefix,x,layers='low,high,line',priorities='0,10,0',buffer=4):
    q=urllib.parse.urlencode(dict(layers=layers,priorities=priorities,buffer=buffer,renderer='cpu'))
    h,b=ok(base,f'{prefix}/composite/1/{x}/1.png?'+q);assert h['Cache-Control']=='no-store';return b
def stitch(tiles):
    out=Image.new('RGBA',(512,256))
    for x,b in enumerate(tiles):out.paste(rgba(b),(x*256,0))
    return out
def has(img,c):return any(px[3]>0 and px[c]>150 and all(px[k]<25 for k in range(3) if k!=c) for px in img.getdata())
def request_wms(base,prefix,layers,priorities):
    q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=f'{-O},{-O},{O},0',WIDTH=512,HEIGHT=256,LAYERS=layers,STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,PRIORITIES=priorities,renderer='cpu'))
    return rgba(ok(base,prefix+'/wms?'+q)[1])
def check_zip(base,prefix,tiles):
    req={'zoom':1,'tile_range':{'x_min':0,'x_max':1,'y_min':1,'y_max':1},'layers':[{'id':k} for k in ['low','high','line']], 'renderer':'cpu','shared_declutter':{'buffer':4,'priorities':[0,10,0]}}
    _,raw=ok(base,prefix+'/exports/xyz','POST',req)
    with zipfile.ZipFile(io.BytesIO(raw)) as z:
        assert z.testzip() is None
        assert set(z.namelist())=={'composite/1/0/1.png','composite/1/1/1.png','manifest.json'}
        for x,t in enumerate(tiles):same(rgba(z.read(f'composite/1/{x}/1.png')),rgba(t))
        manifest=json.loads(z.read('manifest.json'));assert manifest['complete'] and manifest['expected_tiles']==2 and manifest['format']=='xyz-composite-archive-v1'
        assert manifest['shared_declutter']=={'buffer':4.,'priorities':[0,10,0]}
        if prefix:assert manifest['project']==prefix.rsplit('/',1)[1]
    req['layers'][0]['opacity']=.5;assert call(base,prefix+'/exports/xyz','POST',req)[0]==400

def warm_saved_group(base,prefix,buffer=11):
    # This buffer has not yet been rendered in this scope. A saved ZIP of two
    # tiles must populate the *same* final PNG cache used by the XYZ route.
    ids=['low','high','line'];priorities=[0,10,0]
    req={'zoom':1,'tile_range':{'x_min':0,'x_max':1,'y_min':1,'y_max':1},
         'layers':[{'id':k} for k in ids],'renderer':'cpu',
         'shared_declutter':{'buffer':buffer,'priorities':priorities}}
    def archive(expect):
        _,raw=ok(base,prefix+'/exports/xyz','POST',req)
        with zipfile.ZipFile(io.BytesIO(raw)) as z:
            assert z.testzip() is None
            manifest=json.loads(z.read('manifest.json'))
            assert manifest['complete'] and manifest['expected_tiles']==2
            assert manifest['composite_cache']==expect,manifest['composite_cache']
            return [z.read(f'composite/1/{x}/1.png') for x in [0,1]]
    tiles=archive({'hits':0,'rendered':2})
    q=urllib.parse.urlencode(dict(layers=','.join(ids),priorities=','.join(map(str,priorities)),buffer=buffer,renderer='cpu'))
    for x,png in enumerate(tiles):
        h,actual=ok(base,f'{prefix}/composite/1/{x}/1.png?'+q)
        assert h['X-Map-Cache']=='HIT' and actual==png
    assert archive({'hits':2,'rendered':0})==tiles
    # A draft alteration must not use or overwrite the saved cache.
    preview={'layers':[{'id':'low'},{'id':'high'},{'id':'line','opacity':0}],
             'renderer':'cpu','buffer':buffer,'priorities':priorities}
    h,draft=ok(base,f'{prefix}/composite/1/0/1.png','POST',preview)
    assert h['X-Map-Cache']=='MISS' and draft!=tiles[0]
    h,saved=ok(base,f'{prefix}/composite/1/0/1.png?'+q)
    assert h['X-Map-Cache']=='HIT' and saved==tiles[0]
    # Ordered layer IDs, priorities and exact buffer are part of the key.
    for changes in [
        {'layers':'high,low,line','priorities':'10,0,0'},
        {'priorities':'0,11,0'},
        {'buffer':buffer+1}
    ]:
        alt=dict(layers=','.join(ids),priorities=','.join(map(str,priorities)),buffer=buffer,renderer='cpu')
        alt.update(changes)
        h,_=ok(base,f'{prefix}/composite/1/0/1.png?'+urllib.parse.urlencode(alt))
        assert h['X-Map-Cache']=='MISS',changes
    return tiles

with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d);make(root)
    with server(root) as b:
        for id,c in [('low',0),('high',2)]:
            img=stitch([ok(b,f'/tiles/{id}/1/{x}/1.png?renderer=cpu')[1] for x in [0,1]]);assert has(img,c)
        url='/composite/1/0/1.png?layers=low,high,line&priorities=0,10,0&renderer=cpu'
        headers,first=ok(b,url);assert headers['X-Map-Cache']=='MISS'
        headers,repeated=ok(b,url);assert headers['X-Map-Cache']=='HIT' and first==repeated
        headers,_=ok(b,url+'&buffer=8');assert headers['X-Map-Cache']=='MISS'
        tiles=[comp(b,'',x) for x in [0,1]];wide=stitch(tiles)
        assert has(wide,2) and has(wide,1) and not has(wide,0)
        same(wide,request_wms(b,'','low,high,line','0,10,0'))
        check_zip(b,'',tiles)
        warm_saved_group(b,'')
        reversed_=stitch([comp(b,'',x,'high,low,line','10,0,0') for x in [0,1]])
        same(wide,reversed_)
        flipped=stitch([comp(b,'',x,priorities='10,0,0') for x in [0,1]])
        assert has(flipped,0) and has(flipped,1) and not has(flipped,2)
        # 32 configured sources, only two actual overlay candidate layers.
        # Preserve base order, even when original geometry is interspersed with
        # 25 no-overlay layers, an empty candidate scene and an inactive layer.
        small_ids=['underlay','low','line','high','above']
        small_prior=[0,0,0,10,0]
        all_ids=small_ids+[f'base-{i:02}' for i in range(25)]+['empty','outside-zoom']
        all_prior=small_prior+[0]*27
        joined=','.join(all_ids);pr=','.join(map(str,all_prior))
        big=[comp(b,'',x,joined,pr) for x in [0,1]]
        expected=stitch([comp(b,'',x,','.join(small_ids),','.join(map(str,small_prior))) for x in [0,1]])
        same(stitch(big),expected)
        changed_order=['above','low','line','high','underlay']
        swapped=stitch([comp(b,'',x,','.join(changed_order),','.join(map(str,small_prior))) for x in [0,1]])
        assert expected.tobytes()!=swapped.tobytes()
        same(stitch(big),request_wms(b,'',joined,pr))
        req={'zoom':1,'tile_range':{'x_min':0,'x_max':1,'y_min':1,'y_max':1},'layers':[{'id':k} for k in all_ids],'renderer':'cpu','shared_declutter':{'buffer':4,'priorities':all_prior}}
        _,raw=ok(b,'/exports/xyz','POST',req)
        with zipfile.ZipFile(io.BytesIO(raw)) as z:
            manifest=json.loads(z.read('manifest.json'));assert manifest['complete'] and manifest['expected_tiles']==2
            for x,t in enumerate(big):same(rgba(z.read(f'composite/1/{x}/1.png')),rgba(t))
        # Existing independent ZIP max16 and total 4096 layer operation budget remain.
        independent={k:v for k,v in req.items() if k!='shared_declutter'}
        assert call(b,'/exports/xyz','POST',independent)[0]==400
        oversized={**req,'zoom':8,'tile_range':{'x_min':0,'x_max':15,'y_min':0,'y_max':15}}
        assert call(b,'/exports/xyz','POST',oversized)[0]==400
        # A seventeenth nonempty candidate layer is an explicit atomic tile/WMS error,
        # not silent removal of a layer. More sources do not enlarge overlay budget.
        accepted=['high']+[f'extra-{i}' for i in range(15)]
        ok(b,'/composite/1/0/1.png?'+urllib.parse.urlencode(dict(layers=','.join(accepted),priorities=','.join(['0']*16))))
        over=accepted+['extra-15'];np=','.join(['0']*len(over));ns=','.join(over)
        rejected_path='/composite/1/0/1.png?'+urllib.parse.urlencode(dict(layers=ns,priorities=np))
        for _ in range(2):
            status,h,raw=call(b,rejected_path)
            assert status==422,(status,raw[:200])
            problem=json.loads(raw)
            assert problem['code']=='overlay_budget' and problem['stage']=='candidate_collect' and problem['layer_id']=='extra-15' and problem['retryable'] is False,problem
            assert problem['error']=='shared tile exceeds 16 layers with symbol/label candidates' and problem['omitted_sources']==[],problem
            assert problem['request_id']==int(h['X-Map-Request-Id'])>0 and h['Cache-Control']=='no-store'
            assert not h.get('X-Map-Partial') and not h.get('X-Map-Cache')
        q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=f'{-O},{-O},{O},0',WIDTH=512,HEIGHT=256,LAYERS=ns,STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',PRIORITIES=np,renderer='cpu'))
        status,h,raw=call(b,'/wms?'+q);assert status==422,(status,raw[:200])
        report=ET.fromstring(raw);problem=report.find('ServiceException')
        assert report.tag=='ServiceExceptionReport' and report.attrib['version']=='1.1.1'
        assert problem is not None and problem.attrib['code']=='NoApplicableCode' and problem.text=='shared tile exceeds 16 layers with symbol/label candidates'
        assert int(h['X-Map-Request-Id'])>0 and h['Cache-Control']=='no-store' and h['Content-Type'].startswith('text/xml')
        assert not h.get('X-Map-Partial') and not h.get('X-Map-Cache')
        rejected_zip={**req,'layers':[{'id':k} for k in over],'shared_declutter':{'buffer':4,'priorities':[0]*17}}
        _,raw=ok(b,'/exports/xyz','POST',rejected_zip)
        with zipfile.ZipFile(io.BytesIO(raw)) as z:
            manifest=json.loads(z.read('manifest.json'))
            assert not manifest['complete'] and manifest['written_tiles']==0 and manifest['failed_tiles']==2 and manifest['stop_reason']=='render_errors',manifest
            assert set(z.namelist())=={'manifest.json'}
            assert '16 layers with symbol/label candidates' in json.dumps(manifest['failure_details'])
        too_many=','.join(all_ids+['extra-0']);assert call(b,'/composite/1/0/1.png?layers='+too_many)[0]==400
        caps=json.loads(ok(b,'/exports/xyz/capabilities')[1]);assert caps['max_layers']==16 and caps['max_shared_layers']==32 and caps['max_tiles']==4096
        for q in ['layers=low,low','layers=unknown','layers=high&buffer=33','layers=high&priorities=1,2']:
            assert call(b,'/composite/1/0/1.png?'+q)[0]==400,q
        for slug,color in [('alpha',[0,0,1,1]),('beta',[1,1,0,1])]:
            _,raw=ok(b,'/api/projects/'+slug,'POST',{'title':slug});draft=json.loads(raw)['active']
            for node in draft['nodes']:
                if node['id']=='high':node['style']['point']=color;node['style']['label']['color']=color
            ok(b,'/api/projects/'+slug,'PUT',draft)
        # Both separate saved projects must start with two misses even if
        # root and the other project have exactly these coordinates/IDs.
        alpha_cached=warm_saved_group(b,'/api/projects/alpha')
        beta_cached=warm_saved_group(b,'/api/projects/beta')
        assert stitch(alpha_cached).tobytes()!=stitch(beta_cached).tobytes()
        a=[comp(b,'/api/projects/alpha',x) for x in [0,1]];btiles=[comp(b,'/api/projects/beta',x) for x in [0,1]]
        same(stitch(a),wide);assert stitch(btiles).tobytes()!=wide.tobytes();assert not has(stitch(btiles),2)
        same(stitch(btiles),request_wms(b,'/api/projects/beta','low,high,line','0,10,0'));check_zip(b,'/api/projects/beta',btiles)
        assert call(b,'/api/projects/missing/composite/1/0/1.png?layers=high')[0]==404
        same(stitch([comp(b,'',x) for x in [0,1]]),wide)
print('Shared composition: adjacent XYZ/WMS/ZIP parity, explicit priority, ordered base layers, 32 sources/16 overlays, inactive and empty candidates, bounded ZIP, saved ZIP↔XYZ cache hits/byte parity, draft and scoped isolation, invalid input PASS')

# Real HTTP parity for a heavy overlapping triangle workload under distinct
# process worker limits. The unit/optimized benchmark forces 1..4 actual
# bands; this smoke also checks the public configuration and WMS/XYZ paths.
with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d)
    def lonlat(x,y):
        gx=(1+x/256)/4;gy=(1+y/256)/4  # XYZ z2/x1/y1
        return [360*gx-180,math.degrees(math.atan(math.sinh(math.pi*(1-2*gy))))]
    features=[]
    for i in range(24):
        shift=(i%7)*.4
        ring=[lonlat(8+shift,10),lonlat(247,12+shift),
              lonlat(242-shift,247),lonlat(11,243-shift)]
        ring.append(ring[0])
        features.append(feature('fill-'+str(i),i,{'type':'Polygon','coordinates':[ring]}))
    (root/'heavy.geojson').write_text(json.dumps(collection(*features)))
    layer={'id':'heavy','title':'Heavy','kind':'geojson','path':'heavy.geojson',
           'style':{'fill':[.25,.5,.75,.19],'stroke':[.8,.1,.2,.3],'width':2,'generalize':False}}
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[layer]}))
    xyz='/composite/2/1/1.png?layers=heavy&renderer=cpu'
    wms='/wms?'+urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',
        SRS='EPSG:3857',BBOX=f'{-O/2},0,0,{O/2}',WIDTH=512,HEIGHT=512,LAYERS='heavy',
        STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',renderer='cpu'))
    with server(root,1) as serial:
        one=[ok(serial,path)[1] for path in [xyz,wms]]
    with server(root,4) as multi:
        many=[ok(multi,path)[1] for path in [xyz,wms]]
    assert one==many,'CPU worker setting changed native saved XYZ/WMS PNG bytes'
    assert rgba(one[0]).size==(256,256) and rgba(one[1]).size==(512,512)
    assert rgba(one[0]).getpixel((128,128))[3]>0, 'heavy fixture unexpectedly empty'
print('CPU MAP_CPU_THREADS=1/4: native heavy composite XYZ and multi-tile WMS exact PNG parity PASS (worker cap respects detected CPUs)')
