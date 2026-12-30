"""Managed vector data must not fall through to direct SQL without Tegola.
Explicit separately authorized external PostGIS remains uncached and exact.
Run against the disposable integration PostGIS instance only.
"""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.error,urllib.request
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();container=sys.argv[2]
helper=pathlib.Path(sys.argv[3]).resolve() if len(sys.argv)>3 else None
generation='29ab12cd34ef5678';schema='map_region_'+generation

def sql(query):
 return subprocess.check_output((['docker','exec',container] if container!='local' else [])+['psql','-XAt','-v','ON_ERROR_STOP=1','-U',os.environ.get('TEGOLA_TEST_ADMIN','postgres'),'-d','map_test','-c',query],text=True).strip()
def mvt_stats():
 return int(sql("SELECT coalesce(sum(calls),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query ILIKE '%ST_AsMVT(%'"))
def stats(source_schema=schema):
 return int(sql("SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query LIKE '%"+source_schema+"%' AND query NOT LIKE '%pg_stat_statements%'"))
def xy(z):
 return int((37.6031+180)/360*(1<<z)),int((1-math.asinh(math.tan(math.radians(54.2031)))/math.pi)/2*(1<<z))
def alpha(png):return Image.open(io.BytesIO(png)).convert('RGBA').getchannel('A').getbbox()
# This schema is created and dropped exclusively in the test database.
sql(f"CREATE SCHEMA {schema}; CREATE TABLE {schema}.planet_osm_point (id text PRIMARY KEY,way geometry(Point,3857)); INSERT INTO {schema}.planet_osm_point VALUES ('target',ST_Transform(ST_SetSRID(ST_MakePoint(37.6031,54.2031),4326),3857)); CREATE INDEX ON {schema}.planet_osm_point USING gist(way); GRANT USAGE ON SCHEMA {schema} TO map_reader; GRANT SELECT ON {schema}.planet_osm_point TO map_reader")
sql(f"CREATE SCHEMA map_region; CREATE TABLE map_region.planet_osm_point (LIKE {schema}.planet_osm_point INCLUDING ALL); INSERT INTO map_region.planet_osm_point SELECT * FROM {schema}.planet_osm_point; GRANT USAGE ON SCHEMA map_region TO map_reader; GRANT SELECT ON map_region.planet_osm_point TO map_reader")
try:
 with tempfile.TemporaryDirectory() as work:
  root=pathlib.Path(work);pointer=root/'active-generation';pointer.write_text(generation)
  style={'point':[1,0,0,1],'radius':7,'generalize':False}
  table={'id':'points','schema':schema,'table':'planet_osm_point','geometry_column':'way'}
  legacy_table={**table,'id':'legacy-points','schema':'map_region'}
  cfg={'renderer':'cpu','layers':[{'id':'ordinary','title':'Explicit direct fixture','kind':'postgis','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','table':schema+'.planet_osm_point','geometry_column':'way','style':style}], 'catalog':{'sources':[{'id':'regional','title':'Managed fixture','dsn_env':'MAP_REGION_DSN','tables':[table,legacy_table]},{'id':'external','title':'Separate explicit direct authority','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[table,legacy_table]}]}}
  (root/'config.json').write_text(json.dumps(cfg))
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
  env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_REGION_DSN=env['MAP_TILE_TEST_POSTGIS_DSN'],MAP_POSTGIS_FINAL_STATIC_GENERATION=generation,MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_DIR=str(root/'tile-cache'),MAP_DISK_TILE_CACHE_EPOCH='uncached-project-proof',MAP_DISK_TILE_CACHE_MAX_MIB='32',MAP_TEGOLA_ACTIVATION='0',MAP_MVT_ENABLE='1',MAP_SAVED_SQL='1',MAP_TEGOLA_EXTERNAL_REVISIONS_JSON='{"regional":"not-an-attestation"}',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
  def request(path,body=None,method=None):
   q=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'})
   try:
    with urllib.request.urlopen(q,timeout=65) as resp:return resp.status,resp.read()
   except urllib.error.HTTPError as e:return e.code,e.read()
  def obj(path,body=None,method=None):
   code,data=request(path,body,method);assert code==200,(path,code,data[:500]);return json.loads(data)
  def project(name):return '/api/projects/'+name
  def create(name,source,table_id="points"):
   obj(project(name),{'title':name,'clone_configured':False},'POST')
   layer={'kind':'layer','id':'p','title':'Point','source_id':'source','filter':{'op':'eq','column':'id','value':'target'},'min_zoom':1,'max_zoom':22,'style':style}
   nodes=[layer] if source!='regional' else [layer,{**layer,'id':'p2','title':'Same managed source','style':{**style,'radius':5}}]
   obj(project(name),{'title':name,'sources':[{'kind':'catalog','id':'source','source_id':source,'table_id':table_id}],'nodes':nodes},'PUT')
  def render(name,z):
   x,y=xy(z);layers='p,p2' if name in ('managed','legacy') else 'p';return request(project(name)+f'/composite/{z}/{x}/{y}.png?layers={layers}&renderer=cpu')
  def assert_managed():
   before=stats()
   for z in (8,14,18,22):
    code,data=render('managed',z);assert code==503 and json.loads(data)['code']=='tegola_generation_unavailable',(z,code,data)
   time.sleep(.5);assert stats()==before,(before,stats())
   state=obj(project('managed')+'/healthz');assert state['postgis_source']['queries_started']==0 and state['tegola_cache']['required'] is True,state
  with (root/'server.log').open('a') as log:
   def boot():
    p=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
    for _ in range(250):
     try:
      if request('/healthz')[0]==200:return p
     except OSError:pass
     if p.poll() is not None:break
     time.sleep(.1)
    if p.poll() is None:p.terminate();p.wait(10)
    raise AssertionError('renderer readiness')
   def stop(p):p.terminate();p.wait(10)
   p=boot()
   try:
    create('managed','regional');create('direct','external');assert_managed()
    state=obj(project('direct')+'/healthz');assert state['tegola_cache']['required'] is False and not state['tegola_cache']['selected'],state
    # A user can deliberately bypass all managed generation/PNG caches.
    # It never silently changes the default managed policy for other projects.
    create('managed-sql','regional');scope=project('managed-sql')
    direct_draft=obj(scope)['active'];direct_draft['direct_sql']=True
    obj(scope,direct_draft,'PUT')
    state=obj(scope+'/healthz');assert state['tegola_cache']['direct_sql'] and not state['tegola_cache']['required'] and not state['tegola_cache']['selected'] and not state['disk_tile_cache']['enabled'],state
    before=stats();code,uncached_first=render('managed-sql',14);assert code==200 and alpha(uncached_first),(code,uncached_first[:100])
    code,data=render('managed-sql',14);assert code==200 and data==uncached_first and stats()==before+2,(code,before,stats())
    assert obj(scope+'/healthz')['postgis_source']['queries_completed']==2
    assert (root/'tile-cache').is_dir() and not list((root/'tile-cache').glob('*.bin'))
    # Native direct WMS uses the same full-resolution PostGIS geometry.
    import urllib.parse
    edge=math.pi*6378137; x,y=xy(14);resolution=2*edge/(1<<14)
    bbox=[-edge+x*resolution,edge-(y+1)*resolution,-edge+(x+1)*resolution,edge-y*resolution]
    q=urllib.parse.urlencode({'SERVICE':'WMS','VERSION':'1.1.1','REQUEST':'GetMap','SRS':'EPSG:3857','BBOX':','.join(map(str,bbox)),'WIDTH':256,'HEIGHT':256,'LAYERS':'p','STYLES':'','FORMAT':'image/png','TRANSPARENT':'TRUE','DECLUTTER':'shared','BUFFER':4,'PRIORITIES':'0','renderer':'cpu'})
    code,wms=request(scope+'/wms?'+q);assert code==200 and alpha(wms),(code,wms[:100])
    # Compatible simple PBF style is served by the regular direct route, not Tegola.
    code,pbf=request(scope+f'/mvt/p/14/{x}/{y}.pbf');assert code==200 and pbf,(code,pbf[:100])
    assert not list((root/'tile-cache').glob('*.bin'))
    # Disable the mode again; no managed source may fall back to SQL.
    direct_revision=obj(scope)['revision'];direct_draft=obj(scope)['active']
    assert request(scope+'/tegola/plan',{'revision':direct_revision,'cache_maxzoom':22},'POST')[0]==409
    direct_draft['direct_sql']=False;obj(scope,direct_draft,'PUT')
    before=stats();code,data=render('managed-sql',14);assert code==503 and stats()==before,(code,before,stats())
    direct_draft['direct_sql']=True;obj(scope,direct_draft,'PUT')
    print('EXPLICIT_MANAGED_SQL_PASS repeat fresh native queries, no MVT/PNG generation, toggle scoped to project')
    # Caller SELECT is still lowered/verified read-only. This unversioned
    # authorized external query has no Tegola generation attestation.
    query_scope=project('saved-live-sql')
    obj(query_scope,{'title':'Saved live SQL','clone_configured':False},'POST')
    raw_sql=f'SELECT id, way AS shape FROM "{schema}".planet_osm_point'
    binding={'kind':'query','id':'q','source_id':'external','sql':raw_sql,'geometry':{'column':'shape','srid':3857,'geometry_type':'Point','fields':{'id':'String'}}}
    query_draft={'title':'Saved live SQL','direct_sql':True,'sources':[binding],'nodes':[{'kind':'layer','id':'p','title':'Query point','source_id':'q','filter':{'op':'eq','column':'id','value':'target'},'min_zoom':1,'max_zoom':22,'style':style}]}
    saved_query=obj(query_scope,query_draft,'PUT')['active']
    assert saved_query['sources'][0]['data_revision']=='direct-live-v1' and len(saved_query['sources'][0]['source_fingerprint'])==64,saved_query['sources'][0]
    code,saved_first=render('saved-live-sql',14);assert code==200 and alpha(saved_first),(code,saved_first[:100])
    code,data=render('saved-live-sql',14);assert code==200 and data==saved_first,(code,data[:100])
    assert obj(query_scope+'/healthz')['postgis_source']['queries_completed']==2
    assert request(query_scope,{**saved_query,'direct_sql':False},'PUT')[0]==400
    assert obj(query_scope)['active']==saved_query
    assert not list((root/'tile-cache').glob('*.bin'))
    print('EXPLICIT_SAVED_LIVE_SQL_PASS verified source metadata, no attestation, native geometry, no cache')
    create('legacy','regional','legacy-points');create('legacy-external','external','legacy-points')
    prior=stats('map_region');code,data=render('legacy',14);assert code==503 and json.loads(data)['code']=='tegola_generation_unavailable',data
    rev=obj(project('legacy'))['revision'];plan=obj(project('legacy')+'/tegola/plan',{'revision':rev,'cache_maxzoom':22},'POST');assert not plan['compile_ready'] and any(i['reason']=='managed_generation_verification_required' for i in plan['issues']),plan
    assert stats('map_region')==prior
    code,data=render('legacy-external',14);assert code==200 and alpha(data) and stats('map_region')==prior+1,(code,prior,stats('map_region'))
    before=stats();code,first=render('direct',14);assert code==200 and alpha(first),(code,first[:100])
    code,second=render('direct',14);assert code==200 and first==second and stats()==before+2,(code,before,stats())
    assert obj(project('direct')+'/healthz')['postgis_source']['queries_completed']==2
    # A legacy saved preference is ignored without deleting its file.
    legacy=root/'projects'/'managed'/'parent-cache-mode-v1.json'
    assert legacy.parent.is_dir();legacy.write_text('"compact"')
    active=legacy.parent/'active.json';saved_bytes=active.read_bytes();saved=obj(project('managed'));revision=saved['revision'];assert saved['active']['nodes'][0]['id']=='p'
    stop(p);env.pop('MAP_POSTGIS_FINAL_STATIC_GENERATION');env.pop('MAP_POSTGIS_FINAL_STATIC_POINTER');p=boot()
    assert_managed();assert legacy.read_text()=='"compact"';assert request(project('managed')+'/cache/mode')[0]==404
    assert obj(scope)['active']['direct_sql'] and obj(scope+'/healthz')['tegola_cache']['direct_sql']
    before=stats();code,uncached_reopened=render('managed-sql',14);assert code==200 and uncached_reopened==uncached_first and stats()==before+1,(code,before,stats())
    assert obj(query_scope)['active']==saved_query
    code,saved_reopened=render('saved-live-sql',14);assert code==200 and saved_reopened==saved_first,(code,saved_reopened[:100])
    reopened=obj(project('managed'));assert reopened['revision']==revision and reopened['active']==saved['active'] and active.read_bytes()==saved_bytes
    if helper is not None:
     stop(p)
     for name in ('export','cache','ipc'):(root/name).mkdir(mode=0o700)
     env.update(MAP_POSTGIS_FINAL_STATIC_GENERATION=generation,MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_TEGOLA_ACTIVATION='1',MAP_TEGOLA_IPC_BINARY=str(helper),MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'))
     p=boot();before=stats();before_mvt=mvt_stats();plan=obj(project('managed')+'/tegola/plan',{'revision':revision,'cache_maxzoom':22},'POST');assert plan['compile_ready'] and not plan['issues'],plan
     assert plan['data_revision']==generation and stats()==before and mvt_stats()==before_mvt
     x,y=xy(14);activated=obj(project('managed')+'/tegola/activate',{'revision':revision,'cache_maxzoom':22,'probe':[14,x,y],'allow_quantized_preview':True},'POST');assert activated['active'] and activated['data_revision']==generation,activated
     assert 0<mvt_stats()-before_mvt<=plan['query_groups'],(before_mvt,mvt_stats(),plan['query_groups'])
     code,first=render('managed',14);assert code==200 and alpha(first),(code,first[:100])
     warm_mvt=mvt_stats();code,second=render('managed',14);assert code==200 and first==second and stats()==before and mvt_stats()==warm_mvt
     reopened=obj(project('managed'));assert reopened['revision']==revision and reopened['active']==saved['active'] and active.read_bytes()==saved_bytes and legacy.read_text()=='"compact"'
     print('TEGOLA_EXISTING_PROJECT_ACTIVATION_PASS same database and saved revision, exact project bytes untouched, direct SQL0, repeat MVT SQL0')
    print('TEGOLA_REQUIRED_PASS managed z8/14/18/22 zero SQL with absent generation, external direct repeat exact two SQL, old preference unchanged')
   finally:
    if p.poll() is None:stop(p)
    if sys.exc_info()[0]:print((root/'server.log').read_text()[-16000:],file=sys.stderr)
finally:
 sql(f'DROP SCHEMA {schema} CASCADE; DROP SCHEMA map_region CASCADE')
