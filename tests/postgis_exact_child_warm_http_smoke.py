"""Actual immutable PostGIS exact z15 raw disk fallback + compact ancestor.
The foreground z14 paint is never an eager parent query. Both freshly visible
z22 paints and all four sibling regions survive cold restart without SQL.
"""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.parse,urllib.request
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();container=sys.argv[2]
generation='d1e2f30415263748';schema='map_region_'+generation
def xy(z,loc):
 lon,lat=loc;n=1<<z
 return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
def ll(z,x,y):
 n=1<<z;return x/n*360-180,math.degrees(math.atan(math.sinh(math.pi*(1-2*y/n))))
def sql(query):
 return subprocess.check_output(['docker','exec',container,'psql','-v','ON_ERROR_STOP=1','-XAt','-U','postgres','-d','map_test','-c',query],text=True).strip()
def stats(parent=False):
 q="SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT LIKE '%pg_stat_statements%' AND query LIKE '%"+schema+"%'"
 if parent:q+=" AND query LIKE '%ST_XMin(Box3D%'"
 return int(sql(q))
def wait(fn,timeout=40):
 end=time.monotonic()+timeout
 while time.monotonic()<end:
  result=fn()
  if result:return result
  time.sleep(.1)
 raise AssertionError('bounded background drain did not converge')
def alpha(png):return Image.open(io.BytesIO(png)).convert('RGBA').getchannel('A').getbbox()
x,y=xy(14,(37.6031,54.2031));west,north=ll(14,x,y);width=360/(1<<14)
# Four independent visible child cores; the dense cluster is in the z14
# 1200px halo AND all four z15 halos, but outside the reduced z14 384px halo and every z16 halo.
points=[ll(15,2*x+dx+.5,2*y+dy+.5) for dx in range(2) for dy in range(2)]
dense=(west-width*1.8,ll(14,x+.5,y+.5)[1])
def geom(p):return f"ST_Transform(ST_SetSRID(ST_MakePoint({p[0]},{p[1]}),4326),3857)"
sql(f"CREATE SCHEMA {schema}; CREATE TABLE {schema}.planet_osm_point (id text,kind text,way geometry(Point,3857)); INSERT INTO {schema}.planet_osm_point SELECT 'dense-'||i,'base',{geom(dense)} FROM generate_series(1,8001)i; "+''.join(f"INSERT INTO {schema}.planet_osm_point VALUES ('base-{i}','base',{geom(p)}),('detail-{i}','detail',{geom(p)});" for i,p in enumerate(points))+f" GRANT USAGE ON SCHEMA {schema} TO map_reader; GRANT SELECT ON {schema}.planet_osm_point TO map_reader;")
try:
 with tempfile.TemporaryDirectory() as work:
  root=pathlib.Path(work);pointer=root/'active';pointer.write_text(generation+'\n')
  config={'renderer':'cpu','layers':[],'catalog':{'sources':[{'id':'regional','title':'Exact child fixture','dsn_env':'MAP_REGION_DSN','tables':[{'id':'points','schema':schema,'table':'planet_osm_point','geometry_column':'way'}]}]}}
  (root/'config.json').write_text(json.dumps(config))
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  base=f'http://127.0.0.1:{port}';scope='/api/projects/exact-child-warm'
  env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
  env.update(MAP_CONFIG=str(root/'config.json'),MAP_REGION_DSN=env['MAP_TILE_TEST_POSTGIS_DSN'],MAP_POSTGIS_FINAL_STATIC_GENERATION=generation,MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_POSTGIS_QUERY_CACHE_TTL_SECS='30',MAP_POSTGIS_QUERY_CACHE_MODE='read-write',MAP_POSTGIS_PARENT_ZOOM='14,18',MAP_POSTGIS_PARENT_MAX_ZOOM='22',MAP_POSTGIS_PARENT_TTL_SECS='300',MAP_POSTGIS_PARENT_DISK_DIR=str(root/'parent-cache'),MAP_POSTGIS_PARENT_DISK_MAX_MIB='unlimited',MAP_POSTGIS_EXACT_DISK='1',MAP_POSTGIS_EXACT_DISK_DIR=str(root/'exact-cache'),MAP_POSTGIS_EXACT_DISK_MAX_MIB='unlimited',MAP_POSTGIS_EXACT_DISK_RESERVE_MIB='256',MAP_POSTGIS_QUERY_CACHE_EPOCH='exact-child-warm-fixture',MAP_POSTGIS_PARENT_INTERACTIVE_POLICY='background',MAP_DISK_TILE_CACHE_MODE='off',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
  env.pop('RUST_LOG',None)
  def get(path,body=None,method=None):
   req=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'})
   with urllib.request.urlopen(req,timeout=90) as response:
    assert response.status==200 and response.headers.get('X-Map-Partial') is None,(path,response.headers)
    return response.read(),int(response.headers.get('X-Map-Request-Id','0'))
  def obj(path,body=None,method=None):return json.loads(get(path,body,method)[0])
  def health():return obj(scope+'/healthz')['postgis_query_cache']['parent']
  def tile(z,p):
   tx,ty=xy(z,p)
   return get(scope+f'/composite/{z}/{tx}/{ty}.png?layers=a,latent,latent-copy&renderer=cpu')
  def node(id,kind,lo):return {'kind':'layer','id':id,'title':id,'source_id':'src','filter':{'op':'eq','column':'kind','value':kind},'min_zoom':lo,'max_zoom':22,'style':{'point':[0,0,1,1] if kind=='base' else [1,0,0,1],'radius':5,'generalize':False}}
  with (root/'server.log').open('a+') as log:
   def boot():
    p=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
    def ready():
     assert p.poll() is None
     try:return obj('/healthz')['status']=='ok'
     except (OSError,ValueError):return None
    wait(ready,25);return p
   proc=boot()
   try:
    obj(scope,{'title':'Exact child warm','clone_configured':False},'POST')
    obj(scope,{'title':'Exact child warm','sources':[{'kind':'catalog','id':'src','source_id':'regional','table_id':'points'}],'nodes':[node('a','base',14),node('latent','detail',22),node('latent-copy','detail',22)]},'PUT')
    before=stats(True);seed,rid=tile(14,points[0]);assert alpha(seed)
    def drained():
     p=health();return p if p['background_drained']>=1 else None
    p=wait(drained)
    assert p['complete_blocks']==2 and p['loads_started']==7 and p['density_ledger_writes']==5,p
    assert stats(True)-before==7,p
    assert p['background_attempt_limit']>=p['background_started']
    assert p['background_exact_started']==p['background_exact_completed']==p['background_exact_finished']==4 and p['background_exact_attempt_limit']>=4,p
    assert p['coverage']['complete'] is False,p  # the dense z14 raw block does not exist!
    statuses={r['id']:r['status'] for r in p['coverage']['layers']}
    assert statuses=={'a':'fallback','latent':'ready','latent-copy':'ready'},statuses
    # Foreground never runs a parent probe and no duplicate signature query.
    log.flush();log.seek(0)
    events=[json.loads(line)['fields'] for line in log if line.startswith('{') and 'map_observability' in line]
    assert rid and not any(e.get('request_id')==rid and e.get('operation')=='parent_probe' for e in events)
    log.seek(0,os.SEEK_END)
    proc.terminate();proc.wait(10);proc=boot();assert health()['ram_entries']==0
    before=stats();snapshots={};exact_before=obj(scope+'/healthz')['postgis_query_cache']['exact_disk']['hits']
    # z22 FIRST, then every quadrant at all eight detail zooms. No final
    # PNG reuse; each tile goes through native membership selection.
    for z in [22,*range(15,22)]:
     for loc in points:
      png,_=tile(z,loc);assert alpha(png),(z,loc);snapshots[(z,loc)]=png
    assert stats()==before,(before,stats(),health())
    assert obj(scope+'/healthz')['postgis_query_cache']['exact_disk']['hits']>=exact_before+4,'all four formerly rejected z15 exact raw results recovered from disk'
    proc.terminate();proc.wait(10);env['MAP_POSTGIS_PARENT_ZOOM']='off';env['MAP_POSTGIS_EXACT_DISK']='0';env['MAP_POSTGIS_QUERY_CACHE_MODE']='off';proc=boot();before=stats()
    for (z,loc),expected in snapshots.items():assert tile(z,loc)[0]==expected,(z,loc,'exact independent SQL PNG')
    assert stats()>before
    print('MANAGED EXACT CHILD WARM PASS: dense z14 and all four z15 parent blocks rejected; four exact raw z15 disk results, one compact z14 ancestor instead of sixteen z16 shards, latent z22 alias; all 32 cold child PNGs zero SQL + independent byte exact; coarse coverage remains fallback',flush=True)
   except BaseException:
    log.flush();log.seek(0);print(log.read()[-20000:],file=sys.stderr);raise
   finally:
    if proc.poll() is None:proc.terminate();proc.wait(10)
finally:
 sql(f'DROP TABLE IF EXISTS {schema}.planet_osm_point; DROP SCHEMA IF EXISTS {schema};')
