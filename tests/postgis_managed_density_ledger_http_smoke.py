"""Actual immutable managed z14 density ledger, progressively finer raw shards.
No production data; disposable CI table, real pg_stat_statements and byte-exact PNG oracle.
"""
import hashlib, io, json, math, os, pathlib, socket, subprocess, sys, tempfile, time, urllib.parse, urllib.request
from PIL import Image

binary=pathlib.Path(sys.argv[1]).resolve();container=sys.argv[2]
generation='a1b2c3d4e5f60718';schema='map_region_'+generation
A=(37.6031,54.2031);B=(37.5968,54.2031)
def xy(z,loc):
 lon,lat=loc;n=1<<z
 return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
def sql(query):return subprocess.check_output(['docker','exec',container,'psql','-v','ON_ERROR_STOP=1','-XAt','-U','postgres','-d','map_test','-c',query],text=True).strip()
def stats(parent=False):
 query="SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT LIKE '%pg_stat_statements%' AND query LIKE '%"+schema+"%'"
 if parent:query+=" AND query LIKE '%ST_XMin(Box3D%'"
 return int(sql(query))
def exact_stats(want,parent=False):
 deadline=time.monotonic()+2;actual=stats(parent)
 while actual<want and time.monotonic()<deadline:time.sleep(.03);actual=stats(parent)
 assert actual==want,(actual,want,parent)
def alpha(png):return Image.open(io.BytesIO(png)).convert('RGBA').getchannel('A').getbbox()
assert xy(14,A)==xy(14,B) and xy(16,A)!=xy(16,B)
# Existing 8001 off-screen points reject the z14 parent; another pile is
# inside A's z16 and z17 shard but outside the exact z18 visible query halo.
# B belongs to a different complete z16 shard of the same coarse parent.
sql(f"CREATE SCHEMA {schema}; CREATE TABLE {schema}.planet_osm_point AS SELECT id,geom AS way FROM map_tile_test.parent_dense; INSERT INTO {schema}.planet_osm_point SELECT 'local-dense-'||i,ST_Transform(ST_SetSRID(ST_MakePoint(37.6115,54.2031),4326),3857) FROM generate_series(1,8001)i; INSERT INTO {schema}.planet_osm_point VALUES ('target-b',ST_Transform(ST_SetSRID(ST_MakePoint(37.5968,54.2031),4326),3857)); GRANT USAGE ON SCHEMA {schema} TO map_reader; GRANT SELECT ON {schema}.planet_osm_point TO map_reader;")
try:
 with tempfile.TemporaryDirectory() as work:
  root=pathlib.Path(work);pointer=root/'active';pointer.write_text(generation+'\n')
  config={'renderer':'cpu','layers':[],'catalog':{'sources':[{'id':'regional','title':'Density fixture','dsn_env':'MAP_REGION_DSN','tables':[{'id':'points','schema':schema,'table':'planet_osm_point','geometry_column':'way'}]}]}}
  (root/'config.json').write_text(json.dumps(config))
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
  env.update(MAP_CONFIG=str(root/'config.json'),MAP_REGION_DSN=env['MAP_TILE_TEST_POSTGIS_DSN'],MAP_POSTGIS_FINAL_STATIC_GENERATION=generation,MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0',MAP_POSTGIS_PARENT_ZOOM='14',MAP_POSTGIS_PARENT_MAX_ZOOM='20',MAP_POSTGIS_PARENT_TTL_SECS='1',MAP_POSTGIS_PARENT_DISK_DIR=str(root/'parent-cache'),MAP_POSTGIS_PARENT_DISK_MAX_MIB='unlimited',MAP_POSTGIS_EXACT_DISK='0',MAP_POSTGIS_EXACT_DISK_RESERVE_MIB='256',MAP_POSTGIS_QUERY_CACHE_EPOCH='density-ledger-fixture',MAP_POSTGIS_PARENT_INTERACTIVE_POLICY='eager',MAP_DISK_TILE_CACHE_MODE='off',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
  env.pop('RUST_LOG',None)
  scope='/api/projects/density-ledger'
  def get(path,body=None,method=None):
   req=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'})
   with urllib.request.urlopen(req,timeout=90) as response:
    assert response.status==200 and response.headers.get('X-Map-Partial') is None,(path,response.headers)
    return response.read()
  def obj(path,body=None,method=None):return json.loads(get(path,body,method))
  def health():return obj(scope+'/healthz')['postgis_query_cache']['parent']
  def tile(z,loc):
   x,y=xy(z,loc);return get(scope+f'/composite/{z}/{x}/{y}.png?layers=a&renderer=cpu')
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
    obj(scope,{'title':'Density ledger','clone_configured':False},'POST')
    draft={'title':'Density ledger','sources':[{'kind':'catalog','id':'src','source_id':'regional','table_id':'points'}],'nodes':[{'kind':'layer','id':'a','title':'a','source_id':'src','min_zoom':14,'max_zoom':20,'style':{'point':[0,0,1,1],'radius':5,'generalize':False}}]}
    obj(scope,draft,'PUT')
    # Foreground gives one new finer query per request, not an unbounded
    # recursive scan. The first two attempts use exact child fallback.
    before=stats();parent_before=stats(True);a=tile(18,A);assert alpha(a)
    exact_stats(before+3);exact_stats(parent_before+2,True)
    p=health();assert p['loads_started']==2 and p['complete_blocks']==0 and p['density_ledger_writes']==2,p
    before=stats();parent_before=stats(True);assert tile(18,A)==a
    exact_stats(before+2);exact_stats(parent_before+1,True)
    p=health();assert p['loads_started']==3 and p['density_ledger_writes']==3 and p['complete_blocks']==0,p
    before=stats();assert tile(18,A)==a;exact_stats(before+1)
    p=health();assert p['loads_started']==4 and p['complete_blocks']==1 and p['density_ledger_writes']==3,p
    # The complete z18 shard's larger stored halo also covers z19/20, even
    # though their requested minimum halo is smaller. No extra SQL.
    before=stats();snapshots={(18,A):a}
    for z in (19,20):snapshots[(z,A)]=tile(z,A);assert alpha(snapshots[(z,A)])
    exact_stats(before)
    proc.terminate();proc.wait(10)
    files=list((root/'parent-cache').glob('*/*/*.managed.bin'));assert len(files)==4,files
    assert sum(f.read_bytes()[40:]==b'DENS1' for f in files)==3,files
    # Preserve checksum and source identity, age ONLY the disposable store
    # beyond all finite TTLs; both complete shards and density ledger persist.
    for f in files:
     buf=f.read_bytes();raw=(int(time.time()*1000)-172800000).to_bytes(8,'little')+buf[40:]
     name=f.name.encode();f.write_bytes(hashlib.sha256(len(name).to_bytes(8,'little')+name+raw).digest()+raw)
    proc=boot();before=stats()
    for (z,loc),png in snapshots.items():assert tile(z,loc)==png
    exact_stats(before);assert health()['loads_started']==0,health()
    # B is a different child region of the SAME known-dense z14 ancestor.
    # After restart the durable marker prevents a repeated ancestor SELECT.
    before=stats();parent_before=stats(True);b=tile(18,B);assert alpha(b)
    exact_stats(before+1);exact_stats(parent_before+1,True)
    p=health();assert p['density_ledger_hits']>=1 and p['density_ledger_writes']==0 and p['loads_started']==1 and p['complete_blocks']==1,p
    before=stats();snapshots[(18,B)]=b
    for z in (19,20):snapshots[(z,B)]=tile(z,B);assert alpha(snapshots[(z,B)])
    exact_stats(before)
    proc.terminate();proc.wait(10);proc=boot();before=stats()
    for (z,loc),png in snapshots.items():assert tile(z,loc)==png
    exact_stats(before);assert health()['loads_started']==0,health()
    # Explicit source refresh clears all density markers and coverage shards;
    # no old rejection can suppress the new generation's actual probe.
    clear=obj(scope+'/query-cache/clear/a',{},'POST');assert clear['complete'] and clear['parent_blocks_removed']>=5,clear
    assert not list((root/'parent-cache').glob('*/*/*.managed.bin'))
    before=stats();assert tile(18,A)==a;exact_stats(before+3)
    # Uncached exact PostgreSQL oracle for every original child PNG.
    proc.terminate();proc.wait(10);env['MAP_POSTGIS_PARENT_ZOOM']='off';proc=boot();before=stats()
    for (z,loc),png in snapshots.items():assert tile(z,loc)==png,(z,loc)
    exact_stats(before+len(snapshots))
    print('MANAGED DENSITY LEDGER PASS: three real dense ancestor/shard rejections, bounded z18 refinement, both viewed child regions complete, 48h/restart zero SQL, new B child one query, refresh fence and exact direct PNGs',flush=True)
   except BaseException:
    log.flush();log.seek(0);print(log.read()[-16000:]);raise
   finally:
    if proc.poll() is None:proc.terminate();proc.wait(10)
finally:
 sql(f'DROP TABLE IF EXISTS {schema}.planet_osm_point; DROP SCHEMA IF EXISTS {schema};')
