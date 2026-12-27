#!/usr/bin/env python3
"""Actual indexed PostGIS z4 XYZ/composite/WMS regression and local-render oracle."""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time
from urllib.request import urlopen
from urllib.parse import urlencode
from urllib.error import HTTPError
from PIL import Image
assert os.environ.get('MAP_TILE_TEST_POSTGIS_DSN'), 'read-only fixture DSN required'
binary=pathlib.Path(sys.argv[1]).resolve()
O=20037508.342789244
def style(field=None):
    s={'point':[1,0,0,1],'radius':6,'generalize':False}
    if field:s['feature_zoom']={'field':field,'default_range':[7,22],'categories':{'2':[3,22]}}
    return s
def feat(x,y):return {'type':'Feature','properties':{'tags':{'admin_level':'2'},'category':'4'},'geometry':{'type':'Point','coordinates':[x,y]}}
with tempfile.TemporaryDirectory() as work:
    root=pathlib.Path(work)
    (root/'oracle.geojson').write_text(json.dumps({'type':'FeatureCollection','features':[feat(37,50),feat(55,50)]}))
    layers=[{'id':i,'title':i,'kind':'postgis','style':style(f)} for i,f in [('zoom','tags.admin_level'),('category','category'),('unfiltered',None)]]
    layers.append({'id':'oracle','title':'Oracle','kind':'geojson','path':'oracle.geojson','style':style('tags.admin_level')})
    catalog={'sources':[{'id':'fixture','title':'fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':'features','schema':'map_tile_test','table':'zoom_features','geometry_column':'geom'}]}],'trees':[{'source_id':'fixture','table_id':'features','nodes':[{'kind':'layer','layer_id':i} for i in ('zoom','category','unfiltered')]}]}
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers,'catalog':catalog}))
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    base=f'http://127.0.0.1:{port}';env={**os.environ,'MAP_CONFIG':str(root/'config.json'),'MAP_RENDERER':'cpu','MAP_BIND':f'127.0.0.1:{port}','MAP_PROJECTS_DIR':str(root/'projects'),'MAP_POSTGIS_QUERY_CACHE_TTL_SECS':'30','MAP_FEATURE_INFO_COLUMNS':'id,category','MAP_POSTGIS_LARGE_RENDER':'0'}
    with (root/'renderer.log').open('w+') as log:
        proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            def call(path):
                try:
                    with urlopen(base+path,timeout=60) as r:return r.status,r.read()
                except HTTPError as e:return e.code,e.read()
            def get(path):
                status,raw=call(path);assert status==200,(path,status,raw[:200]);return raw
            def png(path):return Image.open(io.BytesIO(get(path))).convert('RGBA')
            for _ in range(120):
                try:
                    if call('/healthz')[0]==200:break
                except OSError:time.sleep(.2)
            else:raise AssertionError('renderer not ready')
            def same(a,b):
                assert a.size==b.size
                assert all(x==y or (not x[3] and not y[3]) for x,y in zip(a.getdata(),b.getdata())), 'pixel mismatch'
            # Explicit legacy transport budget regression; expanded ordinary
            # source tests separately prove successful dense render by default.
            code,raw=call('/tiles/unfiltered/4/9/5.png');assert code==422 and json.loads(raw)['code']=='feature_budget',(code,raw[:200])
            for x in (9,10):
                db=png(f'/tiles/zoom/4/{x}/5.png');assert db.getchannel('A').getbbox()
                same(db,png(f'/tiles/oracle/4/{x}/5.png'))
                same(png(f'/composite/4/{x}/5.png?layers=zoom&renderer=cpu'),png(f'/composite/4/{x}/5.png?layers=oracle&renderer=cpu'))
            # Same effective strings but different property field: cross-cache poisoning
            # would suppress the category layer or return the nested-field selection.
            cat=png('/composite/4/9/5.png?layers=category&renderer=cpu')
            assert cat.getchannel('A').getbbox()
            assert cat.tobytes()!=png('/composite/4/9/5.png?layers=zoom&renderer=cpu').tobytes()
            step=2*O/16
            bbox=f'{-O+9*step},{O-6*step},{-O+11*step},{O-5*step}'
            q=dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=bbox,WIDTH=512,HEIGHT=256,STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu')
            same(png('/wms?'+urlencode({**q,'LAYERS':'zoom'})),png('/wms?'+urlencode({**q,'LAYERS':'oracle'})))
            # The inspector must use the exact same nested feature visibility
            # pushdown before its bounded candidate query, not expose the
            # 20,001 hidden objects or fail on their raw feature cap.
            px=step/256;mx=37*O/180;my=O*math.log(math.tan(math.pi/4+math.radians(50)/2))/math.pi
            click_bbox=','.join(map(str,[mx-64.5*px,my-64.5*px,mx+64.5*px,my+64.5*px]))
            info={**q,'REQUEST':'GetFeatureInfo','BBOX':click_bbox,'WIDTH':129,'HEIGHT':129,'LAYERS':'zoom','QUERY_LAYERS':'zoom','X':64,'Y':64,'INFO_FORMAT':'application/geo+json','FEATURE_COUNT':20,'INFO_TOLERANCE':0}
            picked=json.loads(get('/wms?'+urlencode(info)))
            assert picked['source_zoom']==4 and [f['properties']['id'] for f in picked['features']]==['visible-west'],picked
            print('PASS: inspector z4 nested feature filter hides 20,001 objects before candidate limit')
            x=int((55+180)/360*128);y=int((1-math.asinh(math.tan(math.radians(50)))/math.pi)/2*128)
            same(png(f'/tiles/zoom/7/{x}/{y}.png'),png(f'/tiles/unfiltered/7/{x}/{y}.png'))
            print('PASS: actual z4 adjacent XYZ, composite, WMS equal to local geometry oracle; different field cache isolation; raw cap retained; z7 detail unchanged')
        except Exception:
            log.seek(0); print(log.read()[-5000:]);raise
        finally:
            proc.terminate();proc.wait(timeout=10)
