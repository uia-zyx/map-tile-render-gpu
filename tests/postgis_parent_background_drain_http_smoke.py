"""Actual PostgreSQL parent idle drain after concurrent viewport traffic.
Uses only the disposable CI fixture; verifies exact child PNGs and SQL counts.
"""
import concurrent.futures, io, json, math, os, pathlib, socket, subprocess, sys, tempfile, threading, time, urllib.parse, urllib.request
from PIL import Image

binary=pathlib.Path(sys.argv[1]).resolve(); container=sys.argv[2]
def xy(z):
 return int((37.6031+180)/360*(1<<z)),int((1-math.asinh(math.tan(math.radians(54.2031)))/math.pi)/2*(1<<z))
def stats(parent=False):
 sql="SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT LIKE '%pg_stat_statements%'"
 if parent:sql+=" AND query LIKE '%ST_XMin(Box3D%'"
 return int(subprocess.check_output(['docker','exec',container,'psql','-XAt','-U','postgres','-d','map_test','-c',sql]).strip())
def alpha(png):return Image.open(io.BytesIO(png)).convert('RGBA').getchannel('A').getbbox()

def wait(fn,seconds=12):
 end=time.monotonic()+seconds
 while time.monotonic()<end:
  value=fn()
  if value:return value
  time.sleep(.05)
 raise AssertionError('Background idle drain did not converge')

with tempfile.TemporaryDirectory() as work:
 root=pathlib.Path(work)
 def layer(id,table,color,lo,hi):return dict(id=id,title=id,kind='postgis',dsn_env='MAP_TILE_TEST_POSTGIS_DSN',table='map_tile_test.'+table,geometry_column='geom',style={'point':color,'radius':5,'generalize':False},min_zoom=lo,max_zoom=hi)
 layers=[layer('base','parent_base',[1,0,0,1],14,20),layer('latent','parent_detail',[0,0,1,1],16,18),layer('wgs','parent_wgs84',[0,1,0,1],14,20),layer('overview','parent_base',[1,1,0,1],12,13)]
 (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers}))
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
 env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0',MAP_POSTGIS_PARENT_ZOOM='12,14',MAP_POSTGIS_PARENT_MAX_ZOOM='20',MAP_POSTGIS_PARENT_TTL_SECS='300',MAP_POSTGIS_PARENT_DISK_DIR=str(root/'parent-cache'),MAP_POSTGIS_PARENT_DISK_MAX_MIB='32',MAP_POSTGIS_QUERY_CACHE_EPOCH='background-drain-fixture',MAP_POSTGIS_PARENT_INTERACTIVE_POLICY='background',MAP_DISK_TILE_CACHE_MODE='off',MAP_RENDER_MAX_ACTIVE='2',MAP_RENDER_QUEUE_WAIT_MS='5000',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
 env.pop('RUST_LOG',None)
 def get(path):
  with urllib.request.urlopen(base+path,timeout=60) as response:
   assert response.status==200 and response.headers.get('X-Map-Partial') is None
   return response.read(),int(response.headers.get('X-Map-Request-Id','0'))
 def health():return json.loads(get('/healthz')[0])['postgis_query_cache']['parent']
 def composite(z,x,y,ids):return get(f'/composite/{z}/{x}/{y}.png?'+urllib.parse.urlencode({'layers':','.join(ids),'renderer':'cpu'}))
 def child(z):return composite(z,*xy(z),['base','latent','wgs'])[0]
 with (root/'server.log').open('a+') as log:
  def boot():
   process=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
   def ready():
    if process.poll() is not None:raise AssertionError('renderer stopped')
    try:return health()
    except (OSError,ValueError):return None
   wait(ready);return process
  proc=boot()
  try:
   # Four concurrent distinct child tiles in a single visible parent region.
   # The renderer may not start speculative parent SQL as part of these requests.
   before=stats(True);x,y=xy(14);barrier=threading.Barrier(4)
   def paint(offset):
    barrier.wait();return composite(15,2*x+offset[0],2*y+offset[1],['base','wgs'])
   with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
    results=list(pool.map(paint,[(0,0),(0,1),(1,0),(1,1)]))
   def complete():
    p=health();coverage=p.get('coverage');return p if coverage and coverage['complete'] and p['complete_blocks']==3 else None
   p=wait(complete);assert p['background_enqueued']>=4 and p['background_coalesced']>=1,p
   assert p['background_started']>=3 and p['loads_started']==3 and p['complete_blocks']==3,p
   assert p['disk']['entries']==3 and {row['id'] for row in p['coverage']['layers']}=={'base','latent','wgs'},p
   assert p['coverage']['tile']==[14,x,y],p
   assert stats(True)-before==3,(before,stats(True),p)
   # No more probes once ready, even if the same four tile requests are repeated.
   before=stats();snapshots={z:child(z) for z in range(16,21)}
   assert all(alpha(png) for png in snapshots.values()) and stats()==before,(before,stats(),health())
   for z,png in snapshots.items():assert child(z)==png
   assert stats()==before and health()['loads_started']==3,health()
   # Verify the foreground never borrowed the background context or started a parent probe.
   log.flush();log.seek(0);events=[json.loads(line)['fields'] for line in log if line.startswith('{') and 'map_observability' in line];log.seek(0,os.SEEK_END)
   rids={rid for _,rid in results};assert rids and not any(e.get('request_id') in rids and e.get('operation')=='parent_probe' for e in events),events[-20:]
   # Disk recovery: an independent process uses the persisted source/filter/z/x/y
   # block for all children, including latent detail, without any native SQL.
   proc.terminate();proc.wait(10);proc=boot();before=stats()
   assert health()['ram_entries']==0,health()
   for z,png in snapshots.items():assert child(z)==png,z
   assert stats()==before and health()['loads_started']==0,health()
   # Recent demand spans distinct viewed directions and configured bands. A
   # distant parent has no shared coverage with the first; z13 has only the
   # overview source in its own band. Both must be retained through a burst.
   before=stats(True);barrier=threading.Barrier(2)
   def paint_region(i):
    barrier.wait()
    return composite(13,*xy(13),['overview']) if i==0 else composite(15,2*(x+8),2*y,['base','wgs'])
   with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:list(pool.map(paint_region,range(2)))
   def multi_complete():
    q=health();return q if q['complete_blocks']==4 and q['disk']['entries']==7 else None
   q=wait(multi_complete);assert q['loads_started']==4 and stats(True)-before==4,(q,before,stats(True))
   print('PARENT MULTI-REGION DRAIN PASS: two viewed zoom bands, distant area, exact 4 additional block SELECTs',flush=True)
   # Exact SQL oracle with all parent caching disabled.
   proc.terminate();proc.wait(10);env['MAP_POSTGIS_PARENT_ZOOM']='off';proc=boot();before=stats()
   for z,png in snapshots.items():assert child(z)==png,('direct SQL parity',z)
   assert stats()>before
   print('PARENT BACKGROUND DRAIN PASS: four concurrent visible tiles coalesced; exactly 3 parent SELECTs and persisted blocks (incl. latent); zero descendant and restart SQL; exact PNG oracle',p,flush=True)
  except BaseException:
   log.flush();log.seek(0);print(log.read()[-16000:]);raise
  finally:
   if proc.poll() is None:proc.terminate();proc.wait(10)
