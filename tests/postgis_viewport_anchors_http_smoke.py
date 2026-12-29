"""Managed viewport integration. Use the disposable CI database only."""
import concurrent.futures
import io, json, math, os, pathlib, socket, subprocess, sys, tempfile, time, urllib.parse, urllib.request
from PIL import Image

binary=pathlib.Path(sys.argv[1]).resolve();container=sys.argv[2]
generation='a1b2c3d4e5f60718';schema='map_region_'+generation
A=(37.6031,54.2031);B=(37.5968,54.2031)
def xy(z,loc):
 lon,lat=loc;n=1<<z
 return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
def sql(query):return subprocess.check_output(((['docker','exec',container] if container!='local' else [])+['psql','-v','ON_ERROR_STOP=1','-XAt','-U','postgres','-d','map_test','-c',query]),text=True).strip()
def stats(parent=False):
 query="SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT LIKE '%pg_stat_statements%' AND query LIKE '%"+schema+"%'"
 if parent:query+=" AND query LIKE '%ST_XMin(Box3D%'"
 return int(sql(query))
def exact_stats(want,parent=False):
 deadline=time.monotonic()+2;actual=stats(parent)
 while actual<want and time.monotonic()<deadline:time.sleep(.03);actual=stats(parent)
 assert actual==want,(actual,want,parent)
def alpha(png):return Image.open(io.BytesIO(png)).convert('RGBA').getchannel('A').getbbox()

sql(f"""CREATE SCHEMA {schema};
CREATE TABLE {schema}.planet_osm_point AS
SELECT 'target'::text AS id, ST_Transform(ST_SetSRID(ST_MakePoint({A[0]},{A[1]}),4326),3857)::geometry(Point,3857) AS way;
GRANT USAGE ON SCHEMA {schema} TO map_reader;
GRANT SELECT ON {schema}.planet_osm_point TO map_reader;""")
try:
 with tempfile.TemporaryDirectory() as work:
  root=pathlib.Path(work);pointer=root/'active';pointer.write_text(generation+'\n')
  config={'renderer':'cpu','layers':[],'catalog':{'sources':[{'id':'regional','title':'Viewport fixture','dsn_env':'MAP_REGION_DSN','tables':[{'id':'points','schema':schema,'table':'planet_osm_point','geometry_column':'way'}]}]}}
  (root/'config.json').write_text(json.dumps(config))
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
  env.update(MAP_CONFIG=str(root/'config.json'),MAP_REGION_DSN=env['MAP_TILE_TEST_POSTGIS_DSN'],MAP_POSTGIS_FINAL_STATIC_GENERATION=generation,MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0',MAP_POSTGIS_PARENT_ZOOM='1,4,8,12,14',MAP_POSTGIS_PARENT_MAX_ZOOM='22',MAP_POSTGIS_PARENT_TTL_SECS='300',MAP_POSTGIS_PARENT_DISK_DIR=str(root/'parent-cache'),MAP_POSTGIS_PARENT_DISK_MAX_MIB='unlimited',MAP_POSTGIS_EXACT_DISK='0',MAP_POSTGIS_EXACT_DISK_RESERVE_MIB='256',MAP_POSTGIS_QUERY_CACHE_EPOCH='viewport-anchors-fixture',MAP_POSTGIS_PARENT_INTERACTIVE_POLICY='regional-auto',MAP_DISK_TILE_CACHE_MODE='off',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
  env.pop('RUST_LOG',None)
  scope='/api/projects/viewport-anchors'
  def get(path,body=None,method=None):
   req=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'})
   with urllib.request.urlopen(req,timeout=90) as response:
    assert response.status==200 and response.headers.get('X-Map-Partial') is None,(path,response.headers)
    return response.read()
  def obj(path,body=None,method=None):return json.loads(get(path,body,method))
  def health():return obj(scope+'/healthz')['postgis_query_cache']['parent']
  def tile(z,loc,ids='a'):
   x,y=xy(z,loc);return get(scope+f'/composite/{z}/{x}/{y}.png?layers={ids}&renderer=cpu')
  with (root/'server.log').open('a+') as log:
   def boot():
    p=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
    for _ in range(150):
     assert p.poll() is None
     try:
      if obj('/healthz')['status']=='ok':return p
     except (OSError,ValueError):pass
     time.sleep(.15)
    p.terminate();p.wait(10);raise AssertionError('renderer readiness')
   proc=boot()
   try:
    obj(scope,{'title':'Viewport anchors','clone_configured':False},'POST')
    draft={'title':'Viewport anchors','sources':[{'kind':'catalog','id':'src','source_id':'regional','table_id':'points'}],'nodes':[{'kind':'layer','id':'a','title':'a','source_id':'src','min_zoom':1,'max_zoom':22,'style':{'point':[0,0,1,1],'radius':5,'generalize':False}}]}
    draft['nodes'].append(dict(draft['nodes'][0],id='latent',title='latent',min_zoom=18,
      filter={'op':'eq','column':'id','value':'target'},style={'point':[1,0,0,1],'radius':3,'generalize':False}))
    obj(scope,draft,'PUT')

    zooms=(8,12,14,15,17,18,20,22)
    assert health()['strict_anchor']==14
    before=stats()
    start=time.monotonic()
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
     results=list(pool.map(lambda z:tile(z,A),(15,17,20,22)))
    assert all(map(alpha,results))
    print("cold concurrent ms",round(1000*(time.monotonic()-start)))
    deadline=time.monotonic()+15
    while health()['complete_blocks']<6 and time.monotonic()<deadline:time.sleep(.1)
    p=health()
    assert p['complete_blocks']==6 and p['loads_started']==6,p
    exact_stats(before+6)
    def sweep(label):
     images={}
     for z in zooms:
      count=stats()
      start=time.monotonic()
      images[z]=tile(z,A,'a,latent' if z>=18 else 'a')
      elapsed=round(1000*(time.monotonic()-start),1)
      assert alpha(images[z]),z
      delta=stats()-count
      print(label,z,elapsed,'ms',delta,'SQL')
      if label!='oracle':assert delta==0,(label,z,delta)
     return images
    ref=sweep('first')
    assert all(ref[z]==img for z,img in zip((15,17),results))
    assert sweep('warm')==ref
    proc.terminate();proc.wait(10)
    proc=boot()
    assert sweep('restart')==ref
    assert health()['strict_served']>=5
    proc.terminate();proc.wait(10)
    env.update(MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_DIR=str(root/'final'),
               MAP_DISK_TILE_CACHE_EPOCH='anchors',MAP_DISK_TILE_CACHE_MAX_MIB='32',
               MAP_POSTGIS_QUERY_CACHE_TTL_SECS='30',MAP_POSTGIS_QUERY_CACHE_MODE='read-write')
    proc=boot()
    assert sweep('png-fill')==ref
    current=obj(scope)
    assert obj(scope,current['active'],'PUT')['revision']==current['revision']
    proc.terminate();proc.wait(10)
    proc=boot()
    assert sweep('png-restart')==ref
    assert obj(scope+'/healthz')['disk_tile_cache']['hits']>=len(zooms)
    assert health()['strict_served']==0
    proc.terminate();proc.wait(10)
    env.update(MAP_DISK_TILE_CACHE_MODE='off',MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0')
    env.update(MAP_POSTGIS_PARENT_ZOOM='off',MAP_POSTGIS_PARENT_INTERACTIVE_POLICY='eager',MAP_POSTGIS_QUERY_CACHE_MODE='off')
    proc=boot()
    assert sweep('oracle')==ref
   finally:
    if sys.exc_info()[0]:print((root/'server.log').read_text()[-24000:],file=sys.stderr)
    proc.terminate();proc.wait(10)
finally:
 sql(f"DROP SCHEMA {schema} CASCADE")
