"""Actual read-only PostgreSQL + configured GeoJSON, hosted GPKG additions and native PNG/WMS."""
import contextlib,io,json,math,os,pathlib,socket,sqlite3,subprocess,sys,tempfile,time
import urllib.error,urllib.parse,urllib.request
from PIL import Image
from osgeo import ogr
BIN=pathlib.Path(sys.argv[1]).resolve(); ROOT=pathlib.Path(__file__).resolve().parents[1]
DSN=os.environ['MAP_TILE_TEST_POSTGIS_DSN']; P='/api/projects/hybrid'; WORLD=20037508.342789244

def call(b,path,method='GET',body=None,revision=None,want=200):
    req=urllib.request.Request(b+path,method=method,data=json.dumps(body).encode() if body is not None else None,headers={'Content-Type':'application/json',**({'If-Match':'"'+revision+'"'} if revision else {})})
    try:
        with urllib.request.urlopen(req,timeout=60) as r:status,headers,data=r.status,r.headers,r.read()
    except urllib.error.HTTPError as e:status,headers,data=e.code,e.headers,e.read()
    assert status==want,(path,status,data[:300]);return headers,data

def obj(b,path,method='GET',body=None,revision=None,want=200):return json.loads(call(b,path,method,body,revision,want)[1])
def image(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
def pixel(lon,lat):return (int((lon+180)/360*256),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*256))
def color(raw,lonlat,expected,stage=''):
    actual=image(raw).getpixel(pixel(*lonlat));assert actual==expected,(stage,lonlat,actual,expected)
def tile(b,host,path=P):return call(b,path+'/tiles/'+host+'/0/0/0.png?renderer=cpu')[1]
def shared(b,host,path=P):return call(b,path+'/composite/0/0/0.png?layers='+host+'&renderer=cpu')[1]
def wms(b,host):
    q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=f'{-WORLD},{-WORLD},{WORLD},{WORLD}',WIDTH=256,HEIGHT=256,LAYERS=host,STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu'))
    return call(b,P+'/wms?'+q)[1]

@contextlib.contextmanager
def server(root):
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    b=f'http://127.0.0.1:{port}'
    env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_TILE_TEST_POSTGIS_DSN=DSN,MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_CONFIG=str(root/'config.json'),MAP_PROJECTS_DIR=str(root/'projects'),MAP_WEB_DIST=str(ROOT/'web/dist'),MAP_AI_ENABLE='0',MAP_MVT_ENABLE='1',MAP_POSTGIS_QUERY_CACHE_MODE='read-write',MAP_POSTGIS_QUERY_CACHE_TTL_SECS='30',MAP_POSTGIS_QUERY_CACHE_DISK_MISS_REUSE='1',MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_DIR=str(root/'cache'),MAP_DISK_TILE_CACHE_EPOCH='hybrid-smoke')
    with (root/'server.log').open('a+') as log:
        proc=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(240):
                assert proc.poll() is None,'renderer exited'
                try:
                    if obj(b,'/healthz')['status']=='ok':break
                except OSError:pass
                time.sleep(.15)
            else:raise AssertionError('renderer readiness')
            yield b
        except Exception:
            log.seek(0); print(log.read()[-6000:]);raise
        finally:
            proc.terminate();proc.wait(timeout=15)

with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d);(root/'projects').mkdir();original=(-95.,-25.);near=(-75.,-25.);wide=(10.,-25.);base_file=root/'base.geojson'
    base_file.write_text(json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','geometry':{'type':'Point','coordinates':original},'properties':{'name':'original'}}]}));base_bytes=base_file.read_bytes()
    reference_file=root/'reference.geojson';reference_file.write_text(json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','geometry':{'type':'Point','coordinates':original},'properties':{'name':'original'}},{'type':'Feature','id':1,'geometry':{'type':'Point','coordinates':near},'properties':{'id':1,'name':'Local feature','note':'Local note'}}]}))
    red=[1,0,0,1];blue=[0,0,1,1]
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','view':{'lon':0,'lat':0,'zoom':2},'layers':[{'id':'base','title':'Configured point','kind':'geojson','path':'base.geojson','style':{'point':red,'radius':6}},{'id':'reference','title':'Reference single scene','kind':'geojson','path':'reference.geojson','style':{'point':red,'radius':6}}], 'catalog':{'sources':[{'id':'fixture','title':'Read only','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':'places','schema':'map_tile_test','table':'places','geometry_column':'geom'},{'id':'halo_dense_poly','schema':'map_tile_test','table':'halo_dense_poly','geometry_column':'geom'}]}]}}))
    draft={'title':'Hybrid','sources':[{'kind':'configured','id':'local-source','layer_id':'base'},{'kind':'catalog','id':'sql-source','source_id':'fixture','table_id':'places'}], 'nodes':[{'kind':'layer','id':id,'source_id':source,'title':id,'style':{'point':red,'radius':6},'visible':True,'opacity':1} for id,source in [('local','local-source'),('sql','sql-source')]]}
    hosts=[('local','draw-'+'a'*16,original,wide),('sql','draw-'+'b'*16,(37.6,55.7),(-45.,30.))]; saved={}
    with server(root) as b:
        project=obj(b,P,'POST',{'title':'Hybrid','clone_configured':False});project=obj(b,P,'PUT',draft,project['revision']);
        other=obj(b,'/api/projects/other','POST',{'title':'Other','clone_configured':False});obj(b,'/api/projects/other','PUT',draft,other['revision'])
        query=lambda:obj(b,P+'/healthz')['postgis_query_cache']
        for host,id,base,addition in hosts:
            before=tile(b,host);original_shared=shared(b,host);color(before,base,(255,0,0,255));color(before,addition,(0,0,0,0));count=query()['queries_completed']
            # Wrong geometry and stale optimistic project revisions are rejected before any append.
            call(b,P+'/drawings/overlay','POST',{'id':id,'layer_id':host,'geometry':'line','expected_revision':project['revision']},want=400)
            old=project['revision'];project=obj(b,P+'/drawings/overlay','POST',{'id':id,'layer_id':host,'geometry':'point','expected_revision':old})
            assert len(project['active']['nodes'])==2 and [n['source_id'] for n in project['active']['nodes']]==['local-source','sql-source']
            assert tile(b,host)==before and shared(b,host)==original_shared
            call(b,P+'/drawings/overlay','POST',{'id':'draw-'+'e'*16,'layer_id':host,'geometry':'point','expected_revision':project['revision']},want=400)
            req={'expected_revision':project['revision'],'expected_data_revision':0,'feature':{'type':'Point','coordinates':addition},'name':'Local feature','note':'Local note'}
            project=obj(b,P+'/drawings/'+id+'/features','POST',req)
            call(b,P+'/drawings/'+id+'/features','POST',req,want=409)
            for stage,raw in [('XYZ',tile(b,host)),('shared',shared(b,host))]:color(raw,base,(255,0,0,255),host+' '+stage+' original');color(raw,addition,(255,0,0,255),host+' '+stage+' addition')
            if host=='sql':assert query()['queries_completed']==count and query()['hits']>0,query()
            assert tile(b,host,'/api/projects/other')==before
            # Existing host only: no extra paint layer and no standalone overlay source.
            layers=obj(b,P+'/layers');assert len(layers)==2 and next(l for l in layers if l['id']==host)['local_additions'] is True
        # Polygon-host source with 20,001 offscreen geometries in the old
        # shared halo. Actual geometry-only bounded query must survive enabling
        # and editing local additions, not revert to broad SQL or stale scene.
        poly_scope='/api/projects/hybrid-polygon';poly_z,poly_x,poly_y=18,158453,83917
        poly_source={'kind':'catalog','id':'poly-source','source_id':'fixture','table_id':'halo_dense_poly'}
        poly_style={'fill':red,'stroke':[0,0,0,0],'width':0,'generalize':False}
        poly_draft={'title':'Hybrid polygon','sources':[poly_source],'nodes':[{'kind':'layer','id':'poly','source_id':'poly-source','title':'Poly','style':poly_style,'visible':True,'opacity':1}]}
        ps=obj(b,poly_scope,'POST',{'title':'Hybrid polygon','clone_configured':False});ps=obj(b,poly_scope,'PUT',poly_draft,ps['revision'])
        poly_path=f'{poly_scope}/composite/{poly_z}/{poly_x}/{poly_y}.png?layers=poly&renderer=cpu';poly_xyz=f'{poly_scope}/tiles/poly/{poly_z}/{poly_x}/{poly_y}.png?renderer=cpu'
        def poly_query():return obj(b,poly_scope+'/healthz')['postgis_query_cache']
        def poly_px(lonlat):
            lon,lat=lonlat;n=1<<poly_z
            return (int(((lon+180)/360*n-poly_x)*256),int(((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n-poly_y)*256))
        base_center=(37.6031,54.20315);added_center=(37.60235,54.20315)
        poly_before=[call(b,path)[1] for path in (poly_xyz,poly_path)]
        for raw in poly_before:
            assert image(raw).getpixel(poly_px(base_center))==(255,0,0,255)
            assert image(raw).getpixel(poly_px(added_center))==(0,0,0,0)
        count=poly_query()['queries_completed'];hits=poly_query()['hits'];assert count>0
        poly_id='draw-'+'d'*16
        ps=obj(b,poly_scope+'/drawings/overlay','POST',{'id':poly_id,'layer_id':'poly','geometry':'polygon','expected_revision':ps['revision']})
        assert [call(b,path)[1] for path in (poly_xyz,poly_path)]==poly_before
        assert poly_query()['queries_completed']==count,poly_query()
        polygon={'type':'Polygon','coordinates':[[[37.6022,54.2030],[37.6025,54.2030],[37.6025,54.2033],[37.6022,54.2033],[37.6022,54.2030]]]}
        ps=obj(b,poly_scope+'/drawings/'+poly_id+'/features','POST',{'expected_revision':ps['revision'],'expected_data_revision':0,'feature':polygon,'name':'Local area','note':'Local note'})
        for path in (poly_xyz,poly_path):
            raw=call(b,path)[1]
            for point in (base_center,added_center):assert image(raw).getpixel(poly_px(point))==(255,0,0,255),(path,point)
        assert poly_query()['queries_completed']==count and poly_query()['hits']>hits,poly_query()
        painted=ps['active'];painted['nodes'][0]['style']['fill']=[0,1,0,1];ps=obj(b,poly_scope,'PUT',painted,ps['revision'])
        for path in (poly_xyz,poly_path):
            raw=call(b,path)[1]
            for point in (base_center,added_center):assert image(raw).getpixel(poly_px(point))==(0,255,0,255),(path,point)
        assert poly_query()['queries_completed']==count,poly_query()
        print('HYBRID POLYGON PASS: 20001 offscreen polygons remain bounded, local add and paint change reuse native data, complete XYZ/composite pixels',flush=True)
        illegal=json.loads(json.dumps(project['active']));illegal['nodes'][1]['filter']={'op':'eq','column':'id','value':'A'}
        call(b,P,'PUT',illegal,project['revision'],want=400)
        illegal=json.loads(json.dumps(project['active']));illegal['nodes'].append({**illegal['nodes'][0],'id':'duplicate-overlay','source_id':hosts[0][1]})
        call(b,P,'PUT',illegal,project['revision'],want=400)
        edited=project['active'];
        for node in edited['nodes']:node['style']['point']=blue
        project=obj(b,P,'PUT',edited,project['revision'])
        for host,id,base,addition in hosts:
            raw=tile(b,host);saved[host]=raw;assert tile(b,host)==raw
            for stage,native in [('XYZ',raw),('shared',shared(b,host)),('WMS',wms(b,host))]:color(native,base,(0,0,255,255),host+' '+stage+' original');color(native,addition,(0,0,255,255),host+' '+stage+' addition')
        assert base_file.read_bytes()==base_bytes
        package=root/'projects/hybrid/drawings.gpkg';ds=ogr.Open(str(package));assert ds is not None
        for host,id,base,addition in hosts:
            layer=ds.GetLayerByName(id.replace('-','_'));assert layer.GetFeatureCount()==1
            feature=layer.GetNextFeature();assert feature.GetField('name')=='Local feature' and feature.GetField('note')=='Local note'
        ds=None
        with sqlite3.connect(package) as conn:assert conn.execute('PRAGMA integrity_check').fetchone()==('ok',)
        # A nearby point pair is intentionally suppressed by shared collision
        # handling. Compare both native paths with an equivalent literal single
        # scene, not two separately rendered layers. Base style is identical.
        for slug,source in [('collision','base'),('collision-reference','reference')]:
            path='/api/projects/'+slug; state=obj(b,path,'POST',{'title':slug,'clone_configured':False})
            config={'title':slug,'sources':[{'kind':'configured','id':'local-source','layer_id':source}], 'nodes':[{'kind':'layer','id':'local','title':'local','source_id':'local-source','style':{'point':red,'radius':6},'visible':True,'opacity':1}]}
            state=obj(b,path,'PUT',config,state['revision'])
            if slug=='collision':
                drawing='draw-'+'c'*16;state=obj(b,path+'/drawings/overlay','POST',{'id':drawing,'layer_id':'local','geometry':'point','expected_revision':state['revision']})
                obj(b,path+'/drawings/'+drawing+'/features','POST',{'expected_revision':state['revision'],'expected_data_revision':0,'feature':{'type':'Point','coordinates':near},'name':'Local feature','note':'Local note'})
        c='/api/projects/collision';r='/api/projects/collision-reference'
        assert tile(b,'local',c)==tile(b,'local',r),'merged native XYZ equals a single source geometry scene'
        assert shared(b,'local',c)==shared(b,'local',r),'merged native shared PNG equals a single source collision scene'
        coll=image(shared(b,'local',c));assert sum(coll.getpixel(pixel(*p))==(255,0,0,255) for p in (original,near))==1,'one colliding same-layer point is suppressed'
        browser=obj(b,'/api/projects/hybrid-browser','POST',{'title':'Hybrid browser','clone_configured':False})
        obj(b,'/api/projects/hybrid-browser','PUT',{'title':'Hybrid browser','sources':draft['sources'][:1],'nodes':draft['nodes'][:1]},browser['revision'])
        if len(sys.argv)>2:subprocess.run(['node',str(ROOT/'tests/drawings_browser_smoke.mjs'),b,sys.argv[2],'hybrid'],cwd=ROOT,check=True,timeout=100)
    with server(root) as b:
        for host,raw in saved.items():assert tile(b,host)==raw
    print('HYBRID DRAWING PASS: actual PostGIS read-only and configured GeoJSON, unchanged base bindings, single layer/style, WMS and XYZ + composite, raw SQL reuse, project isolation, stale/invalid edits rejected, GPKG attributes and restart')
