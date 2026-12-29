"""Actual packaged GDAL worker and optional Rust HTTP cache/timeout oracle."""
import contextlib,concurrent.futures,io,json,math,os,pathlib,signal,socket,statistics,struct,subprocess,sys,tempfile,threading,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
from osgeo import gdal,osr
import numpy as np
gdal.UseExceptions()
HERE=pathlib.Path(__file__).resolve().parents[1]
WORKER=pathlib.Path(os.environ.get('MAP_TEST_RGB_WORKER',HERE/'src/data/raster_rgb_worker.py'))
ENV={**os.environ,'GDAL_CACHEMAX':'64','GDAL_NUM_THREADS':'1','GDAL_PAM_ENABLED':'NO','PROJ_NETWORK':'OFF','OPENBLAS_NUM_THREADS':'1','OMP_NUM_THREADS':'1'}
B=(3799000,7119000,3825600,7141000)
# Actual independent CLI reference, including georeferenced intermediate TIFF.
def oracle(root,path,n,bounds=B):
 with tempfile.TemporaryDirectory(dir=root) as tmp:
  t=pathlib.Path(tmp)/'warp.tif';p=pathlib.Path(tmp)/'tile.png'
  subprocess.run(['gdalwarp','-overwrite','-of','GTiff','-t_srs','EPSG:3857','-te',*map(str,bounds),'-ts',str(n),str(n),'-r','bilinear','-wm','64','-dstalpha',str(path),str(t)],env=ENV,check=True,stdout=subprocess.DEVNULL)
  subprocess.run(['gdal_translate','-of','PNG',str(t),str(p)],env=ENV,check=True,stdout=subprocess.DEVNULL)
  return t.read_bytes(),p.read_bytes()
def rgba(data):return Image.open(io.BytesIO(data)).convert('RGBA').tobytes()
def fixture(p,rgba=False,mask=False,geo=False,rotate=False,offset=0):
 n=1024;ds=gdal.GetDriverByName('GTiff').Create(str(p),n,n,4 if rgba else 3,gdal.GDT_Byte,options=['TILED=YES','BLOCKXSIZE=256','BLOCKYSIZE=256','COMPRESS=DEFLATE','PHOTOMETRIC=RGB'])
 ref=osr.SpatialReference();ref.ImportFromEPSG(4326 if geo else 3857);ds.SetProjection(ref.ExportToWkt());ds.SetGeoTransform((34.14,.001,.0001 if rotate else 0,53.8,.00005 if rotate else 0,-.001) if geo else (3800000,25,2. if rotate else 0,7140000,1. if rotate else 0,-25))
 y,x=np.indices((n,n),dtype=np.int32)
 for i in range(1,ds.RasterCount+1):
  band=ds.GetRasterBand(i);band.SetColorInterpretation(i+2 if i<=3 else gdal.GCI_AlphaBand);data=((x*i+y*(i+2)+3+offset)%253+1).astype(np.uint8)
  if i<=3 and not mask and not rgba:data[:64,:64]=0;band.SetNoDataValue(0)
  if i==4:data[:64,:64]=0;data[64:128,64:128]=128
  band.WriteArray(data)
 if mask:
  ds.CreateMaskBand(gdal.GMF_PER_DATASET);data=np.full((n,n),255,dtype=np.uint8);data[:64,:64]=0;ds.GetRasterBand(1).GetMaskBand().WriteArray(data)
 ds=None
class Worker:
 def __init__(self):
  self.p=subprocess.Popen(['/usr/bin/python3','-I',str(WORKER),'--persistent'],env=ENV,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
  magic,version,reserved=self.header();assert magic==b'RGHI' and 3060200<=version<4000000 and reserved==0,(magic,version,reserved,self.p.poll())
 def header(self):
  v=self.p.stdout.read(12);assert len(v)==12,(v,self.p.poll());return struct.unpack('>4sII',v)
 def read(self,path,n,b=B,raw=True):
  self.p.stdin.write(json.dumps([str(path),*map(str,b),str(n),str(int(raw))]).encode()+b'\n');self.p.stdin.flush()
  h=self.header()
  if h==(b'UNSP',0,0):return None
  assert h==(b'RGGO',0,0),h;assert self.header()==(b'RGPN',0,0)
  magic,a,b=self.header();assert magic==b'RGW1' and 0<=a<=32*1024*1024 and 24<=b<=32*1024*1024
  t=self.p.stdout.read(a);p=self.p.stdout.read(b);assert len(t)==a and len(p)==b
  return t,p
 def close(self):
  self.p.stdin.close();assert self.p.wait(timeout=10)==0,self.p.stderr.read()
 def rss(self):return int(next(l.split()[1] for l in pathlib.Path(f'/proc/{self.p.pid}/status').read_text().splitlines() if l.startswith('VmRSS:')))
def standalone(root):
 paths=[root/(k+'.tif') for k in ('rgb','rgba','mask','geo','cog')]
 fixture(paths[0]);fixture(paths[1],rgba=True);fixture(paths[2],mask=True,rotate=True);fixture(paths[3],geo=True,rotate=True)
 ds=gdal.Translate(str(paths[4]),str(paths[0]),format='COG',creationOptions=['COMPRESS=DEFLATE','BLOCKSIZE=256','OVERVIEWS=AUTO']);ds=None
 ds=gdal.GetDriverByName('GTiff').Create(str(root/'dem.tif'),16,16,1,gdal.GDT_Float32);ds=None
 w=Worker()
 for path in paths:
  for n in (256,512,1024):
   b=(3799000,6880000,3925000,7141000) if path==paths[3] else B
   a=w.read(path,n,b);expected=oracle(root,path,n,b)
   assert a==expected,(path,n,len(a[0]),len(expected[0]))
   im=Image.open(io.BytesIO(a[1])).convert('RGBA');assert im.size==(n,n) and im.getchannel('A').getextrema()[0]==0
   print('NATIVE_RGB_ORACLE',path.name,n,'raw+png exact bytes',len(a[0]),len(a[1]),'rss_kib',w.rss(),flush=True)
 assert w.read(root/'dem.tif',256) is None
 a=w.read(paths[0],256,raw=False);assert a[0]==b'' and a[1]==oracle(root,paths[0],256)[1]
 # Same pathname and process, but no stale dataset retained across requests.
 replacement=root/'replacement.tif';fixture(replacement,offset=73);os.replace(replacement,paths[0]);b=w.read(paths[0],256);assert b==oracle(root,paths[0],256) and b[1]!=a[1]
 w.close()
 # Real process recycle, no hidden extra job accepted.
 w=Worker()
 for i in range(64):assert w.read(paths[0],16,raw=False)[1]
 assert w.p.wait(timeout=5)==0;w.p.stdin.close()
 # Idle process releases actual GDAL memory independently even with no caller.
 w=Worker();assert w.p.wait(timeout=35)==0;w.p.stdin.close()
 print('NATIVE_RGB_WORKER_ORACLE_OK',gdal.VersionInfo(),'exact raw/PNG, RGBA/mask/CRS/COG, unsupported DEM, source replacement, idle exit and recycle',flush=True)
 return paths

def get(base,path,body=None,allow_error=False):
 r=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),headers={'Content-Type':'application/json'})
 try:
  with urllib.request.urlopen(r,timeout=70) as x:return x.read()
 except urllib.error.HTTPError as e:
  if allow_error:return e.code,e.read()
  raise
@contextlib.contextmanager
def server(root,binary,native,cache,trace_warp=False):
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')};env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_PATTERNS_DIR=str(root/'patterns'),MAP_RASTER_RGB_NATIVE='1' if native else '0',MAP_RASTER_SOURCE_CACHE_DIR=str(root/'cache') if cache else '',MAP_RASTER_SOURCE_CACHE_TTL_SECS='600',MAP_RASTER_SOURCE_CACHE_EPOCH='native-rgb-oracle-v1',MAP_CPU_THREADS='4',RUST_LOG='rustmap_raster_worker=debug')
 if trace_warp:env.update(MAP_LOG_FORMAT='json',RUST_LOG='rustmap_raster_worker=debug,map_observability=debug')
 log=root/('native.log' if native else 'legacy.log')
 with log.open('wb') as out:
  proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=out,stderr=subprocess.STDOUT);base=f'http://127.0.0.1:{port}'
  try:
   for _ in range(150):
    try:get(base,'/healthz');break
    except OSError:time.sleep(.1)
    assert proc.poll() is None,'server exited'
   else:raise AssertionError('server readiness')
   cache_stats=json.loads(get(base,'/healthz'))['raster_source_cache']
   assert cache_stats['enabled'] is cache,('source cache configuration mismatch',cache_stats)
   yield base,proc,log
  finally:proc.terminate();proc.wait(timeout=10)
def children(p):
 ids=set()
 for task in pathlib.Path(f'/proc/{p}/task').glob('*/children'):
  try:ids.update(map(int,task.read_text().split()))
  except FileNotFoundError:pass
 return ids
def workers(p):
 out=[]
 for child in children(p):
  try:
   if b'--persistent' in pathlib.Path(f'/proc/{child}/cmdline').read_bytes().split(b'\0'):out.append(child)
  except FileNotFoundError:pass
 return out
def cpu(pid,desc=True):
 def ticks(p):
  try:
   f=pathlib.Path(f'/proc/{p}/stat').read_text().rsplit(')',1)[1].split();return sum(int(f[i]) for i in (11,12,13,14))
  except FileNotFoundError:return 0
 return (ticks(pid)+sum(ticks(c) for c in children(pid)) if desc else ticks(pid))/os.sysconf('SC_CLK_TCK')
def http(root,paths,binary):
 image=paths[4];cfg={'renderer':'cpu','layers':[{'id':'image','title':'Image fixture','kind':'raster','path':image.name},{'id':'alias','title':'Alias','kind':'raster','path':image.name},{'id':'swap','title':'Channels','kind':'raster','path':image.name,'raster_display':{'bands':[3,2,1],'black':0,'white':255,'gamma':1}}]};(root/'config.json').write_text(json.dumps(cfg))
 z=14;span=40075016.685578488/(1<<z);half=20037508.342789244;x=int((3812000+half)/span);y=int((half-7126000)/span)
 def tile(layer='image',xx=x):return f'/tiles/{layer}/{z}/{xx}/{y}.png?renderer=cpu'
 def wms(n):return '/wms?'+urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,B)),WIDTH=n,HEIGHT=n,LAYERS='image',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu'))
 def stats(b):return json.loads(get(b,'/healthz'))['raster_source_cache']
 # A/B/A HTTP server actual entrypoint. Record performance rather than imposing
 # timing thresholds on shared CI hardware; pixels must be exact for all.
 reference={};runs=[]
 for native in (False,True,False):
  with server(root,binary,native,False) as (b,p,log):
   assert not stats(b)['enabled'];results={}
   for n in (256,512,1024):
    u=wms(n);initial=get(b,u);pixels=rgba(initial)
    if n not in reference:reference[n]=pixels
    assert pixels==reference[n]
    for parallel in (1,2,4):
     times=[];cpus=[]
     for _ in range(3):
      start=time.perf_counter();c=cpu(p.pid)
      with concurrent.futures.ThreadPoolExecutor(max_workers=parallel) as e:assert all(rgba(v)==pixels for v in e.map(lambda i:get(b,u),range(parallel)))
      times.append((time.perf_counter()-start)*1000);cpus.append((cpu(p.pid)-c)*1000)
     results[f'{n}/{parallel}']=[round(statistics.median(times),2),round(statistics.median(cpus),2)]
   if native:assert workers(p.pid) and 'native_rgb_worker_render' in log.read_text()
   else:assert not workers(p.pid)
   runs.append(results)
 print('NATIVE_RGB_HTTP_ABA',json.dumps(runs),flush=True)
 # Preserve real source-cache alias and raw/display sharing, then process death.
 with server(root,binary,False,False) as (b,p,log):original=get(b,tile());swapped=get(b,tile('swap'));assert rgba(original)!=rgba(swapped)
 with server(root,binary,True,True) as (b,p,log):
  assert rgba(get(b,tile()))==rgba(original);assert stats(b)['warps_started']==1 and stats(b)['derivations_started']==1
  assert rgba(get(b,tile('alias')))==rgba(original);assert stats(b)['warps_started']==1 and stats(b)['derivations_started']==1
  assert rgba(get(b,tile('swap')))==rgba(swapped);assert stats(b)['warps_started']==1 and stats(b)['derivations_started']==2
  assert len(workers(p.pid))==1;old=workers(p.pid)[0]
  # The child has a real native dataset request pending after SIGSTOP; owning
  # Rust future must kill the paused child instead of retrying another warp.
  os.kill(old,signal.SIGSTOP);start=time.monotonic();err=get(b,tile(xx=x+1),allow_error=True)
  assert isinstance(err,tuple) and err[0]>=400,(err,time.monotonic()-start)
  assert time.monotonic()-start<45
  for _ in range(100):
   if old not in workers(p.pid):break
   time.sleep(.05)
  assert old not in workers(p.pid),'timed-out native GDAL child survived'
  assert get(b,tile(xx=x+1));assert workers(p.pid) and old not in workers(p.pid)
  assert 'native_rgb_worker_render' in log.read_text()
 with server(root,binary,True,True) as (b,p,log):
  assert rgba(get(b,tile()))==rgba(original);assert stats(b)['disk_hits']>=1 and stats(b)['warps_started']==0
  assert not workers(p.pid),'disk hit spawned native GDAL child'
  replacement=root/'replace.tif';fixture(replacement,offset=137);os.replace(replacement,image)
  assert rgba(get(b,tile()))!=rgba(original);assert stats(b)['warps_started']==1 and workers(p.pid)
 print('NATIVE_RGB_HTTP_OK exact pixels, A/B/A, alias and display raw reuse, timeout kill/restart, restart disk hit and source revision',flush=True)

def fetch_wms_with_id(base,url):
 with urllib.request.urlopen(base+url,timeout=70) as r:
  return int(r.headers['x-map-request-id']),r.read()
def rss_tree(pid):
 total=0
 for p in {pid}|children(pid):
  try:
   total+=int(next(l.split()[1] for l in pathlib.Path(f'/proc/{p}/status').read_text().splitlines() if l.startswith('VmRSS:')))
  except (FileNotFoundError,ProcessLookupError,StopIteration):pass
 return total
def uncached_http(root,binary):
 # WMS dimensions are output size, built from 256px source tiles. Use distinct
 # exact z18-aligned nonoverlapping geographic windows in the actual COG.
 # A fresh server process per mode/size makes first request cold; following
 # requests warm the persistent worker but cannot hit any previous PNG.
 # Both source and persistent-raster caches remain disabled for this benchmark.
 half=20037508.342789244;span=2*half/(1<<18)
 x0=math.ceil((3803000+half)/span);y0=math.ceil((half-7137000)/span)
 def window(n,i):
  k=n//256;x=x0+8*(i%5);y=y0+8*(i//5)
  b=(-half+x*span,half-(y+k)*span,-half+(x+k)*span,half-y*span)
  assert 3801600<b[0]<b[2]<3825600 and 7114400<b[1]<b[3]<7138400 # beyond intentional NoData corner
  url='/wms?'+urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,b)),WIDTH=n,HEIGHT=n,LAYERS='image',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu'))
  return url
 def events(log):
  # All benchmark telemetry is structured opt-in output; no substring guesses.
  result=[]
  for line in log.read_text().splitlines():
   if line.startswith('{'):result.append(json.loads(line))
  return result
 def count(e,msg):return sum(v['fields'].get('message')==msg and v['target']=='rustmap_raster_worker' for v in e)
 reference={};runs=[]
 for native in (False,True,False):
  measures={}
  for n in (256,512,1024):
   total=0
   with server(root,binary,native,False,trace_warp=True) as (base,p,log):
    def wave(indices):
     before=events(log);stop=threading.Event();peak=[rss_tree(p.pid)]
     def sample():
      while not stop.wait(.01):peak[0]=max(peak[0],rss_tree(p.pid))
     watcher=threading.Thread(target=sample,daemon=True);watcher.start()
     start=time.perf_counter();c=cpu(p.pid)
     try:
      with concurrent.futures.ThreadPoolExecutor(max_workers=len(indices)) as pool:
       responses=list(pool.map(lambda i:fetch_wms_with_id(base,window(n,i)),indices))
      elapsed=(time.perf_counter()-start)*1000;used=(cpu(p.pid)-c)*1000
     finally:
      peak[0]=max(peak[0],rss_tree(p.pid));stop.set();watcher.join()
     for i,(req,data) in zip(indices,responses):
      pixels=rgba(data);assert len(pixels)==n*n*4 and pixels[3::4].count(255)>n*n//2,('nonempty fixture required',n,i,len(pixels),pixels[3::4].count(255))
      key=(n,i)
      if key in reference:assert pixels==reference[key],('independent legacy RGBA mismatch',key)
      else:
       assert not native
       reference[key]=pixels
     new=events(log)[len(before):];tiles=(n//256)**2
     for req,_ in responses:
      stages=[v['fields'] for v in new if v['target']=='map_observability' and v['fields'].get('request_id')==req and v['fields'].get('message')=='layer_stage']
      # A successful source read for every planned tile, with every PNG miss;
      # never count a warm output as actual GDAL work.
      assert sum(v.get('stage')=='raster_source' and v.get('outcome')=='ok' for v in stages)==tiles,(n,req,stages)
      assert sum(v.get('stage')=='tile_cache' and v.get('outcome')=='miss' for v in stages)==tiles,(n,req,stages)
      assert not any(v.get('stage')=='tile_cache' and v.get('outcome')=='hit' for v in stages)
     render_count=count(new,'native_rgb_worker_render')
     assert render_count==(tiles*len(indices) if native else 0),(n,indices,render_count)
     return [round(elapsed,2),round(used,2),peak[0],tiles*len(indices),count(new,'native_rgb_worker_ready')]
    measures[f'{n}/cold']=wave([0]);total+=1
    assert (bool(workers(p.pid))==native)
    for parallel in (1,2,4):
     values=[]
     for _ in range(3):
      indices=list(range(total,total+parallel));total+=parallel
      values.append(wave(indices))
     measures[f'{n}/warm/{parallel}']=[round(statistics.median(v[0] for v in values),2),round(statistics.median(v[1] for v in values),2),max(v[2] for v in values),sum(v[3] for v in values),sum(v[4] for v in values)]
    assert total==22
  runs.append(measures)
 print('NATIVE_RGB_UNCACHED_HTTP_ABA',json.dumps(runs),flush=True)
 print('NATIVE_RGB_UNCACHED_HTTP_OK disjoint windows; exact RGBA; per-request raster_source and cache miss counts; native invocations; cold/warm; sampled RSS; CPU',flush=True)

if __name__=='__main__':
 with tempfile.TemporaryDirectory() as work:
  root=pathlib.Path(work);paths=standalone(root)
  if len(sys.argv)>1:
   binary=pathlib.Path(sys.argv[1]).resolve()
   http(root,paths,binary)
   # Existing correctness/lifetime test replaced the image. Rebuild a COG
   # fixture once before comparing separate fresh server runs.
   paths[4].unlink()
   ds=gdal.Translate(str(paths[4]),str(paths[0]),format='COG',creationOptions=['COMPRESS=DEFLATE','BLOCKSIZE=256','OVERVIEWS=AUTO']);ds=None
   uncached_http(root,binary)
