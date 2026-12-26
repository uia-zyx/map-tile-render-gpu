"""One real PostGIS union SELECT per compatible query group and exact fallback."""
import contextlib,copy,io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time
import urllib.error,urllib.parse,urllib.request
from PIL import Image
BIN=pathlib.Path(sys.argv[1]).resolve(); ROOT=pathlib.Path(__file__).resolve().parents[1]
DSN=os.environ['MAP_TILE_TEST_POSTGIS_DSN']; P='/api/projects/grouped'; WORLD=20037508.342789244

def call(b,path,method='GET',body=None,revision=None,want=200):
    req=urllib.request.Request(b+path,method=method,data=json.dumps(body).encode() if body is not None else None,headers={'Content-Type':'application/json',**({'If-Match':'"'+revision+'"'} if revision else {})})
    try:
        with urllib.request.urlopen(req,timeout=60) as r:status,headers,data=r.status,r.headers,r.read()
    except urllib.error.HTTPError as e:status,headers,data=e.code,e.headers,e.read()
    assert status==want,(path,status,data[:300]);return headers,data

def obj(b,path,method='GET',body=None,revision=None,want=200):return json.loads(call(b,path,method,body,revision,want)[1])
def pixel(lon,lat):return (int((lon+180)/360*256),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*256))
def color(raw,lonlat,expected):
    actual=Image.open(io.BytesIO(raw)).convert('RGBA').getpixel(pixel(*lonlat));assert actual==expected,(lonlat,actual,expected)
def shared(b,path=P,style=None):
    if style is None:return call(b,path+'/composite/0/0/0.png?layers=red,blue&renderer=cpu')[1]
    return call(b,path+'/composite/0/0/0.png','POST',{'layers':style,'renderer':'cpu'})[1]
def wms(b,path=P):
    q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=f'{-WORLD},{-WORLD},{WORLD},{WORLD}',WIDTH=256,HEIGHT=256,LAYERS='red,blue',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',renderer='cpu'))
    return call(b,path+'/wms?'+q)[1]

@contextlib.contextmanager
def server(root,mode,manual=False,public=False):
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    b=f'http://127.0.0.1:{port}'; env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_TILE_TEST_POSTGIS_DSN=DSN,MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_CONFIG=str(root/'config.json'),MAP_PROJECTS_DIR=str(root/'projects'),MAP_WEB_DIST=str(ROOT/'web/dist'),MAP_AI_ENABLE='0',MAP_POSTGIS_QUERY_CACHE_MODE=mode,MAP_POSTGIS_QUERY_CACHE_TTL_SECS='30',MAP_DISK_TILE_CACHE_MODE='off',MAP_POSTGIS_PARENT_ZOOM='off',MAP_MANUAL_SQL='1' if manual else '0',MAP_PUBLIC_VIEWER='1' if public else '0')
    # Public viewer deliberately cannot start with project storage enabled.
    # Exercise its actual HTTP guard in a valid public configuration.
    if public:env.pop('MAP_PROJECTS_DIR')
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
        finally:proc.terminate();proc.wait(timeout=15)

def eq(c,v):return {'op':'eq','column':c,'value':v}
def node(id,c,filter):return {'kind':'layer','id':id,'source_id':'source','title':id,'style':{'point':c,'radius':5},'visible':True,'opacity':1,'filter':filter}
red=[1,0,0,1];blue=[0,0,1,1]
with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d);(root/'projects').mkdir()
    (root/'base.geojson').write_text('{"type":"FeatureCollection","features":[]}')
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','view':{'lon':0,'lat':0,'zoom':0},'layers':[{'id':'base','title':'Base','kind':'geojson','path':'base.geojson','style':{'point':red,'radius':5}}], 'catalog':{'sources':[{'id':'fixture','title':'Read only','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':t,'schema':'map_tile_test','table':t,'geometry_column':'geom'} for t in ('query_group','parent_dense')]}]}}))
    source={'kind':'catalog','id':'source','source_id':'fixture','table_id':'query_group'}
    draft={'title':'Shared query','view':{'lon':0,'lat':0,'zoom':0},'sources':[source], 'nodes':[{'kind':'group','id':'query','title':'Shared query','query_source_id':'source','filter':eq('enabled',True),'children':[node('red',red,eq('category','red')),node('blue',blue,{'op':'and','children':[{'op':'gte','column':'score','value':5},{'op':'is_null','column':'note'}]})]}]}
    def install(b,p,data):
        r=obj(b,p,'POST',{'title':data['title'],'clone_configured':False})
        return obj(b,p,'PUT',data,r['revision'])
    def stats(b,p=P):return obj(b,p+'/healthz')['postgis_query_cache']
    def count_native():
        if len(sys.argv)<4:return None
        sql="SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query LIKE '%WITH search AS MATERIALIZED%' AND query LIKE '%map_tile_test%query_group%'"
        return int(subprocess.check_output(['docker','exec',sys.argv[3],'psql','-XAt','-U','postgres','-d','map_test','-c',sql],text=True).strip())
    with server(root,'off') as b:
        active=install(b,P,draft)
        req={'source_alias':'source','sql':'SELECT * FROM map_tile_test.query_group WHERE enabled = true'}
        assert obj(b,P+'/available-sources')['manual_sql'] is False
        call(b,P+'/manual-query/validate','POST',req,want=403)
        plain=copy.deepcopy(draft);del plain['nodes'][0]['query_source_id'];install(b,'/api/projects/plain',plain)
        start=stats(b);native=count_native();raw=shared(b);end=stats(b)
        if native is not None:assert count_native()-native==1

        assert end['queries_started']-start['queries_started']==1 and end['queries_completed']-start['queries_completed']==1,(start,end)
        assert raw==shared(b,'/api/projects/plain') and stats(b,'/api/projects/plain')['queries_completed']==2
        color(raw,(-95,-25),(255,0,0,255));color(raw,(-15,-25),(0,0,255,255));color(raw,(65,-25),(0,0,0,0));color(raw,(125,25),(0,0,255,255))
        start=stats(b);assert wms(b)==wms(b,'/api/projects/plain');assert stats(b)['queries_completed']-start['queries_completed']==1
        # A filtered leaf still has its exact individual source query and style.
        for id in ('red','blue'):
            assert call(b,P+'/tiles/'+id+'/0/0/0.png?renderer=cpu')[1]==call(b,'/api/projects/plain/tiles/'+id+'/0/0/0.png?renderer=cpu')[1]
        bad=copy.deepcopy(draft);bad['sources'].append({**source,'id':'other'});bad['nodes'][0]['children'][0]['source_id']='other'
        call(b,P,'PUT',bad,active['revision'],want=400)
        bad=copy.deepcopy(draft);bad['nodes'][0]['children']=[{'kind':'group','id':'nested','title':'nested','query_source_id':'source','children':[]}];call(b,P,'PUT',bad,active['revision'],want=400)
        bad=copy.deepcopy(draft);bad['sources']=[{'kind':'configured','id':'source','layer_id':'base'}];bad['nodes'][0].pop('filter');bad['nodes'][0]['children']=[];call(b,P,'PUT',bad,active['revision'],want=400)
        # Group budget (8001 rows) fails safely, each exact child remains valid.
        dense=copy.deepcopy(draft);dense['sources'][0]['table_id']='parent_dense';dense['nodes'][0].pop('filter')
        dense['nodes'][0]['children']=[node('red',red,eq('id','target')),node('blue',blue,{'op':'ne','column':'id','value':'target'})]
        install(b,'/api/projects/dense-group',dense);raw_dense=shared(b,'/api/projects/dense-group');ds=stats(b,'/api/projects/dense-group')
        assert ds['queries_started']==3 and ds['queries_completed']==2 and ds['query_failures']==1,ds
        dense['nodes'][0].pop('query_source_id');install(b,'/api/projects/dense-plain',dense);assert raw_dense==shared(b,'/api/projects/dense-plain')
        # More complex feature-zoom styles stay on ordinary SQL (no silent filtering).
        edit=[{'id':'red','style':{'point':red,'radius':5,'feature_zoom':{'field':'category','default_range':[1,22],'categories':{'red':[0,22]}}}},{'id':'blue','style':{'point':blue,'radius':5,'feature_zoom':{'field':'category','default_range':[0,22],'categories':{}}}}]
        start=stats(b);assert shared(b,style=edit)==shared(b,'/api/projects/plain',edit);assert stats(b)['queries_completed']-start['queries_completed']==2
    with server(root,'read-write',manual=True) as b:
        start=stats(b);assert shared(b)==raw;end=stats(b);assert end['queries_completed']-start['queries_completed']==1 and end['entries']==2,end
        # Changed style but same query and bounds must reuse exact leaf partitions.
        edit=[{'id':'red','style':{'point':[0,1,0,1],'radius':5}},{'id':'blue'}]
        start=stats(b);paint=shared(b,style=edit);color(paint,(-95,-25),(0,255,0,255));assert stats(b)['queries_completed']==start['queries_completed'],stats(b)
        # SQL-WHERE preview uses metadata only, never raw SQL or a spatial SELECT.
        assert obj(b,P+'/available-sources')['manual_sql'] is True
        endpoint=P+'/manual-query/validate'
        current=obj(b,P);start=stats(b);native=count_native()
        req={'source_alias':'source','sql':"WITH q AS (SELECT * FROM map_tile_test.query_group WHERE enabled = false) SELECT * FROM q WHERE id IN ('c','d') AND NOT (score < 0)"}
        checked=obj(b,endpoint,'POST',req)
        assert checked['executed'] is False and checked['template']['executed'] is False and checked['geometry_column']=='geom'
        assert '$1::boolean' in checked['template']['sql'] and "'c'" not in checked['template']['sql']
        assert checked['filter']=={'op':'and','children':[eq('enabled',False),{'op':'or','children':[eq('id','c'),eq('id','d')]},{'op':'gte','column':'score','value':0}]},checked
        assert stats(b)['queries_completed']==start['queries_completed']
        if native is not None:assert count_native()==native
        for sql in [
            'SELECT * FROM map_tile_test.query_group; DROP TABLE map_tile_test.query_group',
            'SELECT * FROM pg_catalog.pg_shadow',
            'SELECT * FROM map_tile_test.query_group UNION SELECT * FROM map_tile_test.parent_dense',
            'WITH q AS (DELETE FROM map_tile_test.query_group RETURNING *) SELECT * FROM q',
            'SELECT * FROM map_tile_test.query_group FOR UPDATE',
            'SELECT * FROM map_tile_test.query_group WHERE pg_sleep(1) IS NULL',
            'SELECT * FROM map_tile_test.query_group WHERE id = (SELECT id FROM map_tile_test.parent_dense LIMIT 1)',
            'SELECT * FROM map_tile_test.query_group WHERE unknown = 1',
            "SELECT * FROM map_tile_test.query_group WHERE score = 'not integer'",
        ]:call(b,endpoint,'POST',{'source_alias':'source','sql':sql},want=400)
        call(b,endpoint,'POST',{**req,'source_alias':'unknown'},want=400)
        assert obj(b,P)['revision']==current['revision']
        # Apply the validated typed AST, then the native renderer must use only
        # the source’s original geometry and grouped exact SQL selection.
        changed=current['active'];changed['nodes'][0]['filter']=checked['filter']
        obj(b,P,'PUT',changed,current['revision']);start=stats(b);after=shared(b)
        assert stats(b)['queries_completed']-start['queries_completed']==1
        color(after,(-95,-25),(0,0,0,0));color(after,(125,25),(0,0,0,0))
        # C matches both predicates: both isolated leaf colours must be present
        # and the later/higher-priority blue wins the shared collision. Compare
        # the complete image with the independent ordinary-group SQL oracle.
        color(call(b,P+'/tiles/red/0/0/0.png?renderer=cpu')[1],(65,-25),(255,0,0,255))
        color(call(b,P+'/tiles/blue/0/0/0.png?renderer=cpu')[1],(65,-25),(0,0,255,255))
        color(after,(65,-25),(0,0,255,255))
        ordinary=obj(b,'/api/projects/plain');plain_after=copy.deepcopy(changed);plain_after['nodes'][0].pop('query_source_id')
        obj(b,'/api/projects/plain','PUT',plain_after,ordinary['revision']);assert after==shared(b,'/api/projects/plain')
        ui={'title':'Query group browser','sources':[source],'nodes':[],'view':{'lon':0,'lat':0,'zoom':0}}
        install(b,'/api/projects/query-browser',ui)
        if len(sys.argv)>2:subprocess.run(['node',str(ROOT/'tests/query_group_browser_smoke.mjs'),b,sys.argv[2]],cwd=ROOT,check=True,timeout=120)
    with server(root,'read-write',manual=True,public=True) as b:
        assert obj(b,'/healthz')['public_viewer'] is True
        call(b,P+'/manual-query/validate','POST',{'source_alias':'source','sql':'SELECT * FROM map_tile_test.query_group'},want=403)
    print('MANUAL SQL-WHERE PASS: explicit private opt-in, disabled/public rejected, validated CTE typed predicate, hostile SQL blocked, no caller SQL execution or project mutation, native grouped rendering')
    print('QUERY GROUP PASS: native shared SQL, exact independent PNG/WMS, typed NULL/group predicates, source confinement, dense fallback, cache partitions and group filter invalidation')
