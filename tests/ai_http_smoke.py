"""No external calls. Test the actual feature-enabled map server against a loopback fake provider."""
import contextlib,json,os,pathlib,socket,subprocess,sys,threading,time
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from urllib.request import Request,urlopen
from urllib.error import HTTPError
binary=pathlib.Path(sys.argv[1]).resolve()
config=pathlib.Path(sys.argv[2]).resolve()
candidate={'fill':[.2,.3,.1,.9],'stroke':[.15,.22,.11,1],'width':2.5,'point':[.5,.4,.2,.9],'radius':4,'generalize':False}
seen=[]
class Provider(BaseHTTPRequestHandler):
 def do_POST(self):
  length=int(self.headers.get('Content-Length','0'));body=json.loads(self.rfile.read(length))
  seen.append((self.path,self.headers.get('Authorization'),body))
  data=json.dumps({'choices':[{'finish_reason':'stop','message':{'role':'assistant','content':json.dumps(candidate)}}]}).encode()
  self.send_response(200);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(data)));self.end_headers();self.wfile.write(data)
 def log_message(self,*a): pass
provider=ThreadingHTTPServer(('127.0.0.1',0),Provider);threading.Thread(target=provider.serve_forever,daemon=True).start()
def free_port():
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));return sock.getsockname()[1]
def request(base,path,payload=None,headers=None):
 data=None if payload is None else json.dumps(payload).encode()
 req=Request(base+path,data=data,headers={'Content-Type':'application/json',**(headers or {})})
 try:
  with urlopen(req,timeout=10) as r:return r.status,json.loads(r.read())
 except HTTPError as e:
  raw=e.read()
  try:body=json.loads(raw)
  except Exception:body=raw.decode(errors='replace')
  return e.code,body
@contextlib.contextmanager
def renderer(enable,mode=None):
 port=free_port();base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_AI_')}
 env.update(MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_CONFIG=str(config),MAP_AI_ENABLE=mode or ('1' if enable else '0'))
 if enable:env.update(MAP_AI_BASE_URL=f'http://127.0.0.1:{provider.server_port}/v1',MAP_AI_ALLOW_HTTP='1',MAP_AI_MODEL='fixture-model',MAP_AI_API_KEY='fixture-only-not-real',MAP_AI_REQUESTS_PER_MINUTE='1')
 proc=subprocess.Popen([str(binary)],cwd=config.parent,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
 try:
  for _ in range(75):
   try:
    if request(base,'/healthz')[0]==200:break
   except Exception:pass
   if proc.poll() is not None:raise RuntimeError('renderer failed to start')
   time.sleep(.2)
  else:raise RuntimeError('renderer readiness timeout')
  yield base
 finally:
  proc.terminate()
  try:proc.wait(timeout=5)
  except subprocess.TimeoutExpired:proc.kill();proc.wait()
try:
 with renderer(False) as base:
  code,status=request(base,'/ai/style/status');assert code==200 and status['enabled'] is False
  assert request(base,'/ai/style/generate',{'layer_id':'forest','description':'fixture'})[0]==503
 with renderer(False,mode='auto') as base:
  code,status=request(base,'/ai/style/status');assert code==200 and status['enabled'] is False
 with renderer(True,mode='auto') as base:
  code,status=request(base,'/ai/style/status');assert code==200 and status['enabled'] is True and status['feature_compiled'] is True,status
  code,layers=request(base,'/layers');assert code==200
  layer=next(l for l in layers if 'style' in l);payload={'layer_id':layer['id'],'description':'fixture style','current_style':{k:layer['style'][k] for k in candidate}}
  assert request(base,'/ai/style/generate',payload,{'Sec-Fetch-Site':'cross-site'})[0]==403
  assert request(base,'/ai/style/generate',{**payload,'layer_id':'nonexistent-fixture'})[0]==404
  assert request(base,'/ai/style/generate',{**payload,'description':' '})[0]==400
  assert not seen,seen
  # Points has configured label field: omitted current_style exercises server default sanitization.
  code,result=request(base,'/ai/style/generate',{'layer_id':'points','description':'fixture style'})
  assert code==200 and result['preview_only'] is True and set(result['style'])==set(candidate),(code,result)
  for key,want in candidate.items():
   got=result['style'][key]
   if isinstance(want,list):assert all(abs(a-b)<1e-6 for a,b in zip(want,got)) and len(want)==len(got),(key,got)
   else:assert got==want,(key,got)
  assert len(seen)==1,seen
  path,auth,body=seen[0];assert path=='/v1/chat/completions' and auth=='Bearer fixture-only-not-real'
  meta=json.loads(body['messages'][1]['content']);assert set(meta)=={'description','source_kind','current_style'}
  assert set(meta['current_style'])==set(candidate),meta
  assert 'fixture-only-not-real' not in json.dumps(body)
  assert request(base,'/layers')[1]==layers
  assert request(base,'/ai/style/generate',payload)[0]==429
  assert len(seen)==1
 print('integrated AI endpoint: disabled, validation, loopback provider, preview-only, unchanged layers and rate cap passed')
finally:provider.shutdown();provider.server_close()
