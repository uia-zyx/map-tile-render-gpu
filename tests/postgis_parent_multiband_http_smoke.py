"""Actual PostGIS z1–20 bounded blocks, persisted restart, latent prefetch,
adaptive complete split, and exact SQL PNG oracle. Disposable CI DB only."""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();container=sys.argv[2]
def xy(z):
 return int((37.6031+180)/360*(1<<z)),int((1-math.asinh(math.tan(math.radians(54.2031)))/math.pi)/2*(1<<z))
def stats(dense=False):
 sql="SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT LIKE '%pg_stat_statements%'"
 if dense:sql+=" AND query LIKE '%parent_dense%'"
 return int(subprocess.check_output(['docker','exec',container,'psql','-XAt','-U','postgres','-d','map_test','-c',sql]).strip())
def wait_exact_stats(target,dense=False):
 end=time.monotonic()+2.
 value=stats(dense)
 while value<target and time.monotonic()<end:
  time.sleep(.05);value=stats(dense)
 assert value==target,(value,target,dense)
 return value
def alpha(png):return Image.open(io.BytesIO(png)).convert('RGBA').getchannel('A').getbbox()
with tempfile.TemporaryDirectory() as work:
 root=pathlib.Path(work)
 def layer(id,table,style,**kwargs):return dict(id=id,title=id,kind='postgis',dsn_env='MAP_TILE_TEST_POSTGIS_DSN',table='map_tile_test.'+table,geometry_column='geom',style=style,**kwargs)
 red={'point':[1,0,0,1],'radius':5,'generalize':False}
 green={'point':[0,1,0,1],'radius':5,'generalize':False}
 layers=[layer('base','parent_base',red,min_zoom=1,max_zoom=20),layer('latent','parent_detail',green,min_zoom=6,max_zoom=7),layer('dense','parent_dense',green,visible=False,min_zoom=14,max_zoom=20)]
 (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers}))
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
 env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0',MAP_POSTGIS_PARENT_ZOOM='1,4,8,12,14',MAP_POSTGIS_PARENT_MAX_ZOOM='20',MAP_POSTGIS_PARENT_TTL_SECS='300',MAP_POSTGIS_PARENT_DISK_DIR=str(root/'parent-cache'),MAP_POSTGIS_PARENT_DISK_MAX_MIB='64',MAP_POSTGIS_QUERY_CACHE_EPOCH='multiband-fixture-1',MAP_DISK_TILE_CACHE_MODE='off',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
 env.pop('RUST_LOG',None)
 def get(path,with_id=False):
  try:
   with urllib.request.urlopen(base+path,timeout=65) as r:
    raw=r.read()
    return (raw,int(r.headers['X-Map-Request-Id'])) if with_id else raw
  except urllib.error.HTTPError as e:raise AssertionError((path,e.code,e.read()[:500])) from e
 def tile(id,z,with_id=False):
  x,y=xy(z);return get(f'/tiles/{id}/{z}/{x}/{y}.png?renderer=cpu',with_id)
 def health():return json.loads(get('/healthz'))['postgis_query_cache']['parent']
 def composite(id,z):
  x,y=xy(z);return get(f'/composite/{z}/{x}/{y}.png?layers={id}&renderer=cpu')
 with (root/'server.log').open('a+') as log:
  def boot():
   proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
   for _ in range(150):
    try:
     get('/healthz');return proc
    except OSError:pass
    if proc.poll() is not None:break
    time.sleep(.15)
   if proc.poll() is None:proc.terminate();proc.wait(10)
   raise AssertionError('renderer readiness')
  proc=boot()
  try:
   assert [(r['min_zoom'],r['max_zoom']) for r in health()['bands']]==[(1,3),(4,7),(8,11),(12,13),(14,20)],health()
   snapshots=[]
   for z in range(1,21):
    before=stats();png=tile('base',z);assert alpha(png),z;after=stats()
    assert after-before==(z==1),(z,before,after,health())
    snapshots.append(('base',z,png))
    if z==4:
     before=stats();assert not alpha(composite('latent',4));p=health()
     assert stats()-before==2 and p['coverage']['complete'],p # explicit eager latent prefetch fills both canonical z4 sources
    if z in (6,7):
     before=stats();png=tile('latent',z);assert alpha(png) and stats()==before,(z,health())
     snapshots.append(('latent',z,png))
   before=stats();dense_before=stats(True);prev=health();png,rid=tile('dense',18,True);assert alpha(png);p=health()
   # Native stats are exact, with a bounded visibility wait after the rejected
   # parent transaction. Also independently require both completed spatial
   # SQL round trips for this request, the actual budget rejection and split.
   assert wait_exact_stats(before+2)==before+2 and wait_exact_stats(dense_before+2,True)==dense_before+2
   assert p['adaptive_loads']==prev['adaptive_loads']+1 and p['adaptive_hits']==prev['adaptive_hits']+1 and p['complete_blocks']==prev['complete_blocks']+1 and p['loads_started']==prev['loads_started']+2,(before,stats(),prev,p)
   log.flush();log.seek(0);events=[json.loads(line) for line in log if line.lstrip().startswith('{')];log.seek(0,os.SEEK_END)
   fields=[e['fields'] for e in events if e.get('target')=='map_observability' and e.get('fields',{}).get('request_id')==rid]
   assert sum(f.get('stage')=='postgis_query' and f.get('outcome')=='ok' for f in fields)==2,fields
   assert any(f.get('message')=='postgis_budget' and f.get('selected_features')==8001 for f in fields),fields
   snapshots.append(('dense',18,png));before=stats()
   for z in (19,20):
    png=tile('dense',z);assert alpha(png) and stats()==before,(z,health());snapshots.append(('dense',z,png))
   # Cold-start disk is authoritative; hot RAM is populated only on use.
   proc.terminate();proc.wait(10);proc=boot();before=stats();assert health()['ram_entries']==0,health()
   for id,z,png in snapshots:assert tile(id,z)==png,(id,z,'cold disk PNG')
   assert stats()==before and health()['loads_started']==0 and health()['disk']['hits']>=4,health()
   # Exact SQL oracle, new process, no source parent or tile disk cache.
   proc.terminate();proc.wait(10);env['MAP_POSTGIS_PARENT_ZOOM']='off';proc=boot();before=stats()
   for id,z,png in snapshots:assert tile(id,z)==png,(id,z,'direct SQL PNG bytes')
   assert stats()-before==len(snapshots),(before,stats(),len(snapshots))
   print('PARENT MULTIBAND PASS: z1–20 ordinary XYZ, one visible z1 fill + earlier covered ancestors reused across all bands; latent z4 prefetch and z6/7 zero SQL; dense parent rejected then complete split z18–20; cold restart zero SQL; all direct exact PNG bytes')
  finally:
   if proc.poll() is None:proc.terminate();proc.wait(10)
   log.seek(0)
   if sys.exc_info()[0]:print(log.read()[-12000:],file=sys.stderr)
