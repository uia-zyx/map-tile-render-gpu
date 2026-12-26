"""Real PostGIS raw parent z14, z15–20 descendants, latent layer and fallback.
Use disposable CI database only, inspect actual spatial SQL executions.
"""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();container=sys.argv[2];O=20037508.342789244
lon,lat=37.6031,54.2031

def xy(z):return int((lon+180)/360*(1<<z)),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*(1<<z))
def stats(exact_only=False):
 sql="SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query LIKE '%WITH search AS MATERIALIZED%' AND query NOT LIKE '%pg_stat_statements%'"
 if exact_only:sql+=" AND query NOT LIKE '%ST_XMin(Box3D%'"
 return int(subprocess.check_output(['docker','exec',container,'psql','-XAt','-U','postgres','-d','map_test','-c',sql]).strip())

def call(base,path,body=None):
 req=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),headers={'Content-Type':'application/json'})
 try:
  with urllib.request.urlopen(req,timeout=65) as r:return r.status,r.read()
 except urllib.error.HTTPError as e:return e.code,e.read()

def get(base,path,body=None):
 status,raw=call(base,path,body);assert status==200,(path,status,raw[:200]);return raw

def render(base,z,ids,fresh=False):
 x,y=xy(z);p=f'/composite/{z}/{x}/{y}.png'
 if fresh:return get(base,p,dict(layers=[{'id':i}for i in ids],renderer='cpu',recover_sources=True,fresh=True))
 return get(base,p+'?'+urllib.parse.urlencode(dict(layers=','.join(ids),renderer='cpu')))

def alpha(png):return Image.open(io.BytesIO(png)).convert('RGBA').getchannel('A').getbbox()
with tempfile.TemporaryDirectory() as work:
 root=pathlib.Path(work)
 def layer(id,table,style,minz=0,maxz=22,visible=True):return dict(id=id,title=id,kind='postgis',dsn_env='MAP_TILE_TEST_POSTGIS_DSN',table='map_tile_test.'+table,geometry_column='geom',style=style,min_zoom=minz,max_zoom=maxz,visible=visible)
 base_style={'point':[1,0,0,1],'radius':5,'generalize':False,'feature_zoom':{'field':'tags.class','default_range':[14,20],'categories':{'detail':[16,18]}}}
 detail_style={'point':[0,0,1,1],'radius':8,'generalize':False,'label':{'field':'name','size':14}}
 layers=[layer('base','parent_base',base_style),layer('detail','parent_detail',detail_style,16,18),layer('wgs','parent_wgs84',base_style),layer('cross','parent_cross',{'stroke':[1,0,0,1],'width':4,'generalize':False},visible=False),layer('dense','parent_dense',{'point':[0,1,0,1],'radius':5,'generalize':False},visible=False)]
 # Keep hidden/off-zoom detail enabled; it must preload without painting.
 (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers}))
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
 env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0',MAP_POSTGIS_PARENT_ZOOM='14',MAP_POSTGIS_PARENT_MAX_ZOOM='20',MAP_POSTGIS_PARENT_TTL_SECS='300',MAP_DISK_TILE_CACHE_MODE='off')
 with (root/'server.log').open('w+') as log:
  proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
  try:
   for _ in range(150):
    try:
     if call(base,'/healthz')[0]==200:break
    except OSError:pass
    if proc.poll() is not None:break
    time.sleep(.15)
   else:raise AssertionError('renderer readiness')
   def health():return json.loads(get(base,'/healthz'))['postgis_query_cache']['parent']
   before=stats();parent=render(base,14,['base','detail','wgs']);after=stats();assert after-before==3,(before,after,health())
   assert parent==render(base,14,['base','wgs']) and alpha(parent)
   p=health();assert p['prefetch_sources']==1 and p['complete_blocks']==3,p
   # Reuse cached raw data even as its visibility changes. Collect all before
   # fresh retries intentionally invalidate source blocks.
   pairs=[];before=stats()
   for z in range(15,21):
    ids=['base','detail','wgs'];data=render(base,z,ids);assert alpha(data),z;pairs.append((z,ids,data))
   assert stats()==before,(before,stats(),health())
   assert render(base,16,['detail'])!=render(base,19,['detail']) and alpha(render(base,16,['detail'])) and not alpha(render(base,19,['detail']))
   assert stats()==before,(before,stats(),health())
   # WMS same child footprint, no database access while source blocks are live.
   z=18;x,y=xy(z);sz=2*O/(1<<z);bbox=[-O+x*sz,O-(y+1)*sz,-O+(x+1)*sz,O-y*sz]
   q=dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,bbox)),WIDTH=256,HEIGHT=256,STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',LAYERS='base,detail,wgs',renderer='cpu')
   wms=get(base,'/wms?'+urllib.parse.urlencode(q));assert alpha(wms);assert stats()==before,(before,stats(),health())
   for z,ids,data in pairs:assert render(base,z,ids,True)==data,('fresh PNG mismatch',z)
   assert stats()>before
   # Uncertain crossing and parent density must use exact child SQL, never
   # return a clipped/partial collection. A fresh exact render is oracle.
   for name in ('cross','dense'):
    before=stats(True);previous=health();cached=render(base,18,[name]);after=stats(True);current=health();assert alpha(cached),(name,current)
    assert after-before==1,(name,before,after,current)
    assert current['loads_started']==previous['loads_started']+1 and current['fallbacks']==previous['fallbacks']+1,(name,previous,current)
    assert current['complete_blocks']==previous['complete_blocks']+(name=='cross'),(name,previous,current)
    assert cached==render(base,18,[name],True)
    if name=='dense':
     before=stats(True);previous=health();assert render(base,18,[name])==cached;current=health()
     assert stats(True)-before==1 and current['loads_started']==previous['loads_started']+1 and current['fallbacks']==previous['fallbacks']+1 and current['complete_blocks']==previous['complete_blocks'],(previous,current)
     log.seek(0);assert 'postgis_budget' in log.read() and 'selected_features=8001' in pathlib.Path(root/'server.log').read_text()
   assert health()['fallbacks']>=2,health()
   print('PARENT CACHE PASS: three full native blocks including latent z16–18 layer; zero spatial SELECTs at z15–20 and WMS; byte-exact fresh PNG; ambiguous crossing and dense block fallback',health())
  except Exception:
   log.seek(0);print(log.read()[-10000:]);raise
  finally:
   if proc.poll() is None:proc.terminate();proc.wait(10)
