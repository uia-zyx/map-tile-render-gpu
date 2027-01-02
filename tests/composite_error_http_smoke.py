"""Actual native HTTP: typed source errors, render budget, malformed body,
strict/partial semantics, and prior omitted source diagnostics on a fatal tile.
Optional container argument is the disposable existing CI PostGIS fixture only.
"""
import io,json,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.error,urllib.request
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve()
container=sys.argv[2] if len(sys.argv)>2 else None
dsn=os.environ.get('MAP_TILE_TEST_POSTGIS_DSN') if container else None
if container: assert dsn and 'host=127.0.0.1' in dsn
def port():
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));return sock.getsockname()[1]
point={'fill':[0,0,0,0],'stroke':[0,0,0,0],'point':[1,0,0,1],'radius':2,'width':0,'generalize':False}
def feat(i):
 return {'type':'Feature','properties':{'id':i},'geometry':{'type':'Point','coordinates':[i%100/1000,(i//100)/1000]}}
def post(ids, recover=True, **extra):return {'layers':[{'id':i} for i in ids],'renderer':'cpu','recover_sources':recover,**extra}
path='/composite/0/0/0.png'
def psql(sql):
 return subprocess.check_output(['docker','exec',container,'psql','-XAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','map_test','-c',sql],text=True).strip()
with tempfile.TemporaryDirectory() as work:
 root=pathlib.Path(work)
 for name,n in [('good',1),('dense',16385)]:
  (root/(name+'.geojson')).write_text(json.dumps({'type':'FeatureCollection','features':[feat(i) for i in range(n)]}))
 layers=[{'id':name,'title':name,'kind':'geojson','path':name+'.geojson','style':point} for name in ['good','dense']]
 layers.append({'id':'offline','title':'Unavailable fixture','kind':'postgis','dsn_env':'ERROR_TEST_OFFLINE_DSN','table':'public.fixture','geometry_column':'geom','style':point})
 if container:
  for name,table in [('timed','places'),('cap','zoom_features')]:
   layers.append({'id':name,'title':name,'kind':'postgis','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','table':'map_tile_test.'+table,'geometry_column':'geom','style':point})
 (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers}))
 http,offline=port(),port()
 env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
 env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{http}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_PATTERNS_DIR=str(root/'patterns'),ERROR_TEST_OFFLINE_DSN=f'host=127.0.0.1 port={offline} dbname=never_send_database user=never_send_user password=NEVER_SEND_PASSWORD',MAP_LOG_FORMAT='json')
 if dsn:env['MAP_TILE_TEST_POSTGIS_DSN']=dsn
 def call(p,body=None):
  raw=json.dumps(body).encode() if body is not None else None
  req=urllib.request.Request(f'http://127.0.0.1:{http}'+p,data=raw,headers={'Content-Type':'application/json'})
  try:
   with urllib.request.urlopen(req,timeout=65) as r:return r.status,r.headers,r.read()
  except urllib.error.HTTPError as e:return e.code,e.headers,e.read()
 def failure(response,status,code,stage,layer,omitted=()):
  actual,h,raw=response
  report=json.loads(raw)
  assert actual==status and report['code']==code and report['stage']==stage and report['layer_id']==layer,(actual,report)
  assert {i['layer_id']:i['code'] for i in report['omitted_sources']}==dict(omitted),report
  assert report['request_id']==int(h['X-Map-Request-Id']) and h['Cache-Control']=='no-store'
  assert not h.get('X-Map-Partial') and not h.get('X-Map-Cache'),h
  assert all(s.encode() not in raw for s in ['NEVER_SEND_PASSWORD','never_send_database','never_send_user',str(root),'SELECT ']),raw
  return report
 def receipt(response,all_failed):
  code,h,raw=response
  assert code==200 and h['X-Map-Partial']=='true' and h['Cache-Control']=='no-store'
  assert h.get('X-Map-Cache')=='MISS'
  report=json.loads(call('/diagnostics/'+h['X-Map-Diagnostic'])[2])
  assert report['all_failed'] is all_failed
  if all_failed:assert Image.open(io.BytesIO(raw)).convert('RGBA').getchannel('A').getextrema()==(0,0)
  return raw,report
 lock=None
 with (root/'server.log').open('wb') as log:
  proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=subprocess.STDOUT)
  try:
   for _ in range(150):
    try:
     if call('/healthz')[0]==200:break
    except OSError:pass
    assert proc.poll() is None,'renderer exited'
    time.sleep(.1)
   else:raise AssertionError('renderer readiness')
   code,h,healthy=call(path,post(['good']));assert code==200 and not h.get('X-Map-Partial')
   assert failure(call(path,post(['offline'],False)),503,'connection_unavailable','source','offline')['retryable']
   raw,report=receipt(call(path,post(['good','offline'],fresh=True)),False);assert raw==healthy and report['rendered']==1
   receipt(call(path,post(['offline'],fresh=True)),True)
   err=failure(call(path,post(['good','offline','dense'],fresh=True)),422,'overlay_budget','candidate_collect','dense',[('offline','connection_unavailable')])
   assert not err['retryable']
   assert failure(call(path,post(['dense'],False)),422,'overlay_budget','candidate_collect','dense')['retryable'] is False
   failure(call(path,{'layers':[{'id':'good','style':{'radius':'NEVER_SEND_PASSWORD'}}]}),422,'invalid_request','validate_request',None)
   failure(call(path,{'layers':[{'id':'good','style':{'radius':-1}}]}),400,'invalid_request','validate_style','good')
   scoped='/api/projects/error-check'; assert call(scoped,{'title':'Error check','clone_configured':True})[0] in (200,201)
   failure(call(scoped+path,post(['offline','dense'],fresh=True)),422,'overlay_budget','candidate_collect','dense',[('offline','connection_unavailable')])
   failure(call(scoped+path,{'layers':[{'id':'good','style':{'radius':'NEVER_SEND_PASSWORD'}}]}),422,'invalid_request','validate_request',None)
   # True source/renderer error chain using the existing disposable PostGIS
   # container. Hold only the fixture table's transaction lock, rollback.
   if container:
    lock=subprocess.Popen(['docker','exec',container,'psql','-X','-v','ON_ERROR_STOP=1','-U','postgres','-d','map_test','-c','BEGIN; LOCK TABLE map_tile_test.places IN ACCESS EXCLUSIVE MODE; SELECT pg_sleep(30); ROLLBACK;'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    for _ in range(50):
     if psql("SELECT count(*) FROM pg_locks WHERE relation='map_tile_test.places'::regclass AND mode='AccessExclusiveLock' AND granted")=='1':break
     assert lock.poll() is None
     time.sleep(.2)
    else:raise AssertionError('fixture lock not acquired')
    assert failure(call(path,post(['timed'],False)),504,'query_timeout','source','timed')['retryable']
    failure(call(path,post(['timed','cap','dense'],fresh=True)),422,'overlay_budget','candidate_collect','dense',[('timed','query_timeout'),('cap','feature_budget')])
   # Failure/partial images never become a valid complete response; the
   # next healthy request returns exact original bytes without restart.
   code,h,after=call(path,post(['good']));assert code==200 and not h.get('X-Map-Partial') and after==healthy
   print('COMPOSITE ERROR PASS: typed strict source failure, actual overlay budget after earlier source omission, malformed body/style, all-omitted tagged receipt, exact healthy recovery; actual PostGIS chain='+str(bool(container)))
  finally:
   if lock is not None:
    try:psql("SELECT pg_cancel_backend(pid) FROM pg_stat_activity WHERE pid<>pg_backend_pid() AND query LIKE 'BEGIN; LOCK TABLE map_tile_test.places IN ACCESS EXCLUSIVE MODE; SELECT pg_sleep(30); ROLLBACK;%'")
    except subprocess.CalledProcessError:pass
    lock.wait(timeout=10)
   proc.terminate();proc.wait(timeout=10)
 # Default DEBUG JSON includes safe error detail for every API failure, even
 # an invalid request where the payload contains a private canary string.
 logs=(root/"server.log").read_text();assert all(v not in logs for v in ("NEVER_SEND_PASSWORD","never_send_database","never_send_user","password=","SELECT ",str(root)))
 records=[json.loads(line).get("fields",{}) for line in logs.splitlines() if line.startswith("{")]
 errors=[record for record in records if record.get("message")=="api_error"]
 assert any(r.get("http_status")==422 and r.get("error_class")=="overlay_budget" and r.get("layer")=="dense" for r in errors),errors
 assert any(r.get("http_status")==503 and r.get("error_class")=="connection_unavailable" and r.get("layer")=="offline" for r in errors),errors
 assert all(r.get("request_id",0)>0 and r.get("reason") and "error_fingerprint" in r for r in errors),errors
 print("API ERROR LOG PASS: all typed failures logged, private payload and DSN excluded",flush=True)
