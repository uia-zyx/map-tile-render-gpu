#!/usr/bin/env python3
"""No external model costs: real server and loopback provider exercising two tool decisions."""
import json,os,pathlib,socket,subprocess,sys,tempfile,threading,time
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from urllib.request import Request,urlopen
from urllib.error import HTTPError
binary=pathlib.Path(sys.argv[1]).resolve();config=pathlib.Path(sys.argv[2]).resolve();seen=[]
class Provider(BaseHTTPRequestHandler):
 def do_POST(self):
  b=json.loads(self.rfile.read(int(self.headers['content-length'])));data=json.loads(b['messages'][1]['content']);seen.append((b,data));
  if not data['observations']:out={'action':'map_info','layer':'L1','columns':[],'filter_json':None,'limit':1,'reply':''}
  else:
   assert data['observations'][0]['tool']=='map_info' and data['observations'][0]['result']['metadata']['feature_count']>0
   out={'action':'finish','layer':None,'columns':[],'filter_json':None,'limit':1,'reply':'Observed real map metadata.'}
  body=json.dumps({'choices':[{'finish_reason':'stop','message':{'role':'assistant','content':json.dumps(out)}}]}).encode()
  self.send_response(200);self.send_header('Content-type','application/json');self.send_header('Content-length',str(len(body)));self.end_headers();self.wfile.write(body)
 def log_message(self,*a):pass
provider=ThreadingHTTPServer(('127.0.0.1',0),Provider);threading.Thread(target=provider.serve_forever,daemon=True).start()
with tempfile.TemporaryDirectory() as work:
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')};env.update(MAP_CONFIG=str(config),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=work,MAP_AI_ENABLE='1',MAP_AI_AGENT='1',MAP_AI_ALLOW_HTTP='1',MAP_AI_BASE_URL=f'http://127.0.0.1:{provider.server_port}/v1',MAP_AI_API_KEY='fixture-only-not-secret',MAP_AI_MODEL='fixture',MAP_AI_AGENT_MODELS='long-fixture=1000000',MAP_AI_REQUESTS_PER_MINUTE='10')
 proc=subprocess.Popen([str(binary)],env=env,cwd=config.parent,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
 try:
  def call(path,payload=None,headers=None):
   req=Request(base+path,data=None if payload is None else json.dumps(payload).encode(),headers={'Content-Type':'application/json',**(headers or {})})
   try:
    with urlopen(req,timeout=60) as r:return r.status,json.load(r)
   except HTTPError as e:return e.code,json.loads(e.read())
  for _ in range(100):
   try:rc,st=call('/ai/agent/status');break
   except OSError:time.sleep(.2)
  else:raise RuntimeError('server not ready')
  assert rc==200 and st['enabled'] and any(m['declared_context_tokens']==1000000 for m in st['models']),st
  _,layers=call('/layers');id=next(l['id'] for l in layers if l['kind']=='geojson');req={'model':'long-fixture','message':'Inspect actual layer','context':'description '*3000,'layers':[id],'consent':True}
  assert call('/ai/agent',{**req,'consent':False})[0]==403
  assert call('/ai/agent',{**req,'model':'not-allowed'})[0]==400
  assert call('/ai/agent',{**req,'model':'fixture'})[0]==413
  assert call('/ai/agent',req,{'Sec-Fetch-Site':'cross-site'})[0]==403
  assert not seen
  rc,out=call('/ai/agent',req);assert rc==200 and out['complete'] and out['read_only'] and len(out['trace'])==1,(rc,out);assert len(seen)==2 and all(b['model']=='long-fixture' for b,_ in seen);assert seen[1][1]['observations'][0]['result']['metadata']['feature_count']>0
  assert call('/layers')[1]==layers
  print('PASS: model allowlist, conservative context budget, consent, two-step tool loop, actual map metadata, no mutations')
 finally:proc.terminate();proc.wait(timeout=10);provider.shutdown();provider.server_close()
