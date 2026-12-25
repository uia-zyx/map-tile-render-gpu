"""Actual CPU server: saved GET/POST parity, scoped draft raster/DEM/vector,
128 configured leaves (125 separately visible polygons) and failure isolation.
Uses the repository's synthetic relief/DEM plus deterministic test polygons.
"""
import contextlib, io, json, math, os, pathlib, shutil, socket, subprocess, sys, tempfile, time
import urllib.error, urllib.request, urllib.parse
from PIL import Image

binary=pathlib.Path(sys.argv[1]).resolve()
data=pathlib.Path(__file__).resolve().parents[1]/'tests/fixtures/regional/data'
z=15;n=2**z
x=int((37.62+180)/360*n)
y=int((1-math.asinh(math.tan(math.radians(54.19)))/math.pi)/2*n)
tile=f'/composite/{z}/{x}/{y}.png'
base_style={'fill':[1,0,0,1],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0,'generalize':False}
ids=['photo','shade','vector']

def call(base,path,method='GET',body=None):
    req=urllib.request.Request(base+path,method=method,data=json.dumps(body).encode() if body is not None else None,headers={'Content-Type':'application/json'})
    try:
        with urllib.request.urlopen(req,timeout=70) as r:return r.status,r.headers,r.read()
    except urllib.error.HTTPError as e:return e.code,e.headers,e.read()
def ok(base,path,method='GET',body=None):
    code,h,b=call(base,path,method,body);assert code==200,(path,code,b[:300]);return h,b
def img(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
def request(layers):return {'layers':layers,'renderer':'cpu'}
def coords(px,py):return [(x+px/256)/n*360-180, math.degrees(math.atan(math.sinh(math.pi*(1-2*(y+py/256)/n))))]
def shape(root,id,px,py,r):
    ring=[coords(px-r,py-r),coords(px+r,py-r),coords(px+r,py+r),coords(px-r,py+r),coords(px-r,py-r)]
    (root/(id+'.geojson')).write_text(json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','properties':{},'geometry':{'type':'Polygon','coordinates':[ring]}}]}))
def fixture(root,many=False):
    for name in ['test-relief.tif','test-dem.tif']:shutil.copyfile(data/name,root/name)
    shape(root,'vector',128,128,20)
    layers=[{'id':'photo','title':'Photo','path':'test-relief.tif','kind':'raster'},
      {'id':'shade','title':'Hillshade','path':'test-dem.tif','kind':'hillshade','opacity':.35},
      {'id':'vector','title':'Polygon','path':'vector.geojson','kind':'geojson','style':base_style}]
    points=[]
    if many:
        for i in range(125):
            px=8+(i%13)*19;py=8+(i//13)*23;id=f'grid-{i:03d}'
            shape(root,id,px,py,4)
            # Unique opaque colors prove individual grid leaves reached the final PNG.
            color=(i+1, 255-i, 17)
            style={**base_style,'fill':[v/255 for v in color]+[1]}
            layers.append({'id':id,'title':id,'path':id+'.geojson','kind':'geojson','style':style})
            points.append((id,(px,py),color+(255,)))
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers,'view':{'lon':37.62,'lat':54.19,'zoom':15}}))
    return points

@contextlib.contextmanager
def server(root,web_dist=None):
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') and 'OPENAI' not in k}
    env.update(MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_AI_ENABLE='0',MAP_CONFIG=str(root/'config.json'),MAP_PROJECTS_DIR=str(root/'projects'))
    if web_dist:env['MAP_WEB_DIST']=str(web_dist)
    proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(150):
            if proc.poll() is not None:raise AssertionError('renderer exited')
            try:
                health=json.loads(ok(base,'/healthz')[1]);break
            except OSError:time.sleep(.1)
        else:raise AssertionError('startup timeout')
        assert health['style_features']['max_composite_layers']==128 and health['style_features']['composite_preview']
        yield base
    finally:
        proc.terminate()
        try:proc.wait(timeout=10)
        except subprocess.TimeoutExpired:proc.kill();proc.wait()

if __name__=='__main__':
    with tempfile.TemporaryDirectory() as d:
        root=pathlib.Path(d);fixture(root)
        with server(root) as b:
            # Basic saved route equivalence and exact shared cache.
            query='?layers='+','.join(ids)+'&renderer=cpu'
            gh,original=ok(b,tile+query);assert gh['X-Map-Cache']=='MISS'
            ph,posted=ok(b,tile,'POST',request([{'id':i} for i in ids]))
            assert posted==original and ph['X-Map-Cache']=='HIT' and ph['Cache-Control']=='no-store'
            original_img=img(original)
            assert original_img.getpixel((128,128))==(255,0,0,255)
            without_shade=img(ok(b,tile,'POST',request([{'id':'photo'},{'id':'shade','opacity':0},{'id':'vector'}]))[1])
            assert original_img.tobytes()!=without_shade.tobytes()
            bare=img(ok(b,tile,'POST',request([{'id':'photo','opacity':0},{'id':'shade','opacity':0},{'id':'vector'}]))[1])
            assert bare.getpixel((100,100))[3]==0
            # Draft raster/hillshade opacity, vector style AND whole order. Compare
            # to an independently persisted config in another scope.
            blue={**base_style,'fill':[0,0,1,1]}
            edits=[{'id':'photo','opacity':.6},{'id':'shade','opacity':.55},{'id':'vector','opacity':.7,'style':blue}]
            draft_h,draft_raw=ok(b,tile,'POST',request(edits));draft_img=img(draft_raw)
            assert draft_h['X-Map-Cache']=='MISS' and draft_img.tobytes()!=original_img.tobytes()
            h2,_=ok(b,tile,'POST',request(edits));assert h2['X-Map-Cache']=='MISS'
            assert ok(b,tile+query)[1]==original
            p='/api/projects/check'
            active=json.loads(ok(b,p,'POST',{'title':'Scoped test'})[1])['active']
            for node,edit in zip(active['nodes'],edits):
                node['opacity']=edit['opacity']
                if 'style' in edit:node['style']=edit['style']
            ok(b,p,'PUT',active)
            persisted=ok(b,p+tile+query)[1]
            assert img(persisted).tobytes()==draft_img.tobytes()
            assert ok(b,tile+query)[1]==original
            # Root rejects invalid/unknown/duplicate requests atomically.
            for invalid in [[{'id':'unknown'}],[{'id':'vector'},{'id':'vector'}],[{'id':'photo','style':base_style}],[{'id':'shade','opacity':1.1}],[{'id':'vector','style':{**base_style,'width':-1}}]]:
                assert call(b,tile,'POST',request(invalid))[0] in (400,422),invalid
            assert call(b,'/api/projects/absent'+tile,'POST',request(edits))[0]==404
            assert ok(b,tile+query)[1]==original
            if os.environ.get('MAP_COMPOSITE_SHOTS'):
                dest=pathlib.Path(os.environ['MAP_COMPOSITE_SHOTS']);dest.mkdir(parents=True,exist_ok=True)
                original_img.save(dest/'saved-composite.png');draft_img.save(dest/'draft-composite.png')
            print('Actual local synthetic fixture raster+DEM+vector GET/POST cache parity, opacity, draft style exact scoped saved parity and validation PASS')
    with tempfile.TemporaryDirectory() as d:
        root=pathlib.Path(d);points=fixture(root,many=True)
        with server(root) as b:
            all_ids=ids+[id for id,_,_ in points]
            assert len(all_ids)==128
            layers=[{'id':id} for id in all_ids]
            h,raw=ok(b,tile,'POST',request(layers));assert h['X-Map-Cache']=='MISS'
            output=img(raw)
            for id,point,expected in points:assert output.getpixel(point)==expected,(id,point,output.getpixel(point),expected)
            h,raw2=ok(b,tile,'POST',request(layers));assert h['X-Map-Cache']=='HIT' and raw2==raw
            assert call(b,tile,'POST',request(layers+[{'id':'vector'}]))[0]==400
            print('All 128 configured leaves included: 125 distinct grid polygon center pixels verify no source omission; saved POST warm cache HIT')
