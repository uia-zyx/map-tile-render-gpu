"""Real PostGIS durable ready-region reuse and exact PNG/query-count oracle.
Uses the disposable map_test fixture database created by the native CI job.
"""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.request
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();container=sys.argv[2]
def xy(z):
 return int((37.6031+180)/360*(1<<z)),int((1-math.asinh(math.tan(math.radians(54.2031)))/math.pi)/2*(1<<z))
def stats():
 query="SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT LIKE '%pg_stat_statements%' AND (query LIKE '%parent_base%' OR query LIKE '%parent_detail%')"
 return int(subprocess.check_output(['docker','exec',container,'psql','-XAt','-U','postgres','-d','map_test','-c',query]).strip())
def alpha(png):return Image.open(io.BytesIO(png)).convert('RGBA').getchannel('A').getbbox()
with tempfile.TemporaryDirectory() as work:
 root=pathlib.Path(work)
 def layer(id,table,color,lo):return dict(id=id,title=id,kind='postgis',dsn_env='MAP_TILE_TEST_POSTGIS_DSN',table='map_tile_test.'+table,geometry_column='geom',style={'point':color,'radius':5,'generalize':False},min_zoom=lo,max_zoom=22)
 layers=[layer('base','parent_base',[1,0,0,1],14),layer('latent','parent_detail',[0,1,0,1],15)]
 (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers}))
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
 env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0',MAP_POSTGIS_PARENT_ZOOM='14,16,20',MAP_POSTGIS_PARENT_MAX_ZOOM='22',MAP_POSTGIS_PARENT_TTL_SECS='300',MAP_POSTGIS_PARENT_INTERACTIVE_POLICY='eager',MAP_POSTGIS_PARENT_DISK_DIR=str(root/'parent-cache'),MAP_POSTGIS_PARENT_DISK_MAX_MIB='64',MAP_POSTGIS_QUERY_CACHE_EPOCH='region-reuse-fixture',MAP_DISK_TILE_CACHE_MODE='off',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
 env.pop('RUST_LOG',None)
 def get(path):
  with urllib.request.urlopen(base+path,timeout=60) as response:return response.read()
 def tile(id,z,x=None,y=None):
  if x is None:x,y=xy(z)
  return get(f'/tiles/{id}/{z}/{x}/{y}.png?renderer=cpu')
 def health():return json.loads(get('/healthz'))['postgis_query_cache']['parent']
 with (root/'log').open('a+') as log:
  def start():
   proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
   for _ in range(150):
    try:get('/healthz');return proc
    except OSError:pass
    if proc.poll() is not None:break
    time.sleep(.15)
   if proc.poll() is None:proc.terminate();proc.wait(10)
   raise AssertionError('renderer readiness')
  def stop(proc):proc.terminate();proc.wait(10)
  proc=start()
  try:
   before=stats()
   assert alpha(tile('base',14))
   # The second source is hidden at z14 but eligible at z15 in the same band.
   x,y=xy(14)
   assert not alpha(get(f'/composite/14/{x}/{y}.png?layers=latent&renderer=cpu'))
   assert stats()-before==2 and health()['complete_blocks']==2,health()
   stop(proc)
   env['MAP_POSTGIS_PARENT_INTERACTIVE_POLICY']='background'
   proc=start();assert health()['ram_entries']==0,health()
   before=stats();snapshots=[]
   # Higher-zoom region, including the formerly hidden layer. No primary z16
   # parent was ever filled; reuse must come from the persisted z14 raw block.
   for id in ('base','latent'):
    png=tile(id,16);assert alpha(png),id;snapshots.append((id,16,*xy(16),png))
   # Adjacent z14 ancestor: the same earlier persisted halo geometrically
   # contains this z15 child, though its primary parent key is absent.
   x,y=xy(14);nx=(x+1)*2;ny=y*2
   png=tile('base',15,nx,ny);snapshots.append(('base',15,nx,ny,png))
   for z in (17,18,20,22):
    png=tile('base',z);snapshots.append(('base',z,*xy(z),png))
   state=health()
   assert stats()==before and state['ancestor_reuse_hits']>=6 and state['region_reuse_hits']==7 and state['loads_started']==0,state
   print('PARENT REGION REUSE PASS: cold disk, higher zoom + latent + neighboring halo, zero spatial SQL',flush=True)
   stop(proc);env['MAP_POSTGIS_PARENT_ZOOM']='off';proc=start();before=stats()
   for id,z,x,y,expected in snapshots:
    assert tile(id,z,x,y)==expected,(id,z,x,y,'direct SQL PNG bytes')
   assert stats()-before==len(snapshots),(before,stats(),len(snapshots))
   print('PARENT REGION REUSE ORACLE PASS: all seven PNGs byte-identical to independent exact spatial SQL',flush=True)
  finally:
   if proc.poll() is None:stop(proc)
   if sys.exc_info()[0]:log.seek(0);print(log.read()[-12000:],file=sys.stderr)
