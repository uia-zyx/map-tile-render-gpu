"""Disposable PostgreSQL transport drops the first startup connection. Verify
read-only native tile reconnects once; permanent failure remains strict/typed.
No fixture data writes or credential logging.
"""
import io,json,os,pathlib,re,select,socket,socketserver,subprocess,sys,tempfile,threading,time,urllib.error,urllib.request
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();repo=pathlib.Path(__file__).resolve().parents[1]
dsn=os.environ['MAP_TILE_TEST_POSTGIS_DSN'];assert 'host=127.0.0.1' in dsn
port_match=re.search(r'\bport=(\d+)\b',dsn);assert port_match;upstream=int(port_match.group(1))
class Proxy(socketserver.ThreadingTCPServer):
 daemon_threads=True;allow_reuse_address=True
 def __init__(self):super().__init__(('127.0.0.1',0),Handler);self.count=0;self.lock=threading.Lock();self.drop=1
class Handler(socketserver.BaseRequestHandler):
 def handle(self):
  with self.server.lock:
   self.server.count+=1;drop=self.server.drop>0
   if drop:self.server.drop-=1
  if drop:return
  try:
   with socket.create_connection(('127.0.0.1',upstream),timeout=10) as dst:
    self.request.settimeout(10);dst.settimeout(10)
    while True:
     ready,_,_=select.select([self.request,dst],[],[],20)
     if not ready:return
     for src in ready:
      data=src.recv(65536)
      if not data:return
      (dst if src is self.request else self.request).sendall(data)
  except OSError:return
proxy=Proxy();threading.Thread(target=proxy.serve_forever,daemon=True).start()
bad_dsn=dsn[:port_match.start(1)]+str(proxy.server_address[1])+dsn[port_match.end(1):]
def call(base,path,method='GET',body=None):
 req=urllib.request.Request(base+path,method=method,data=json.dumps(body).encode() if body is not None else None,headers={'Content-Type':'application/json'})
 try:
  with urllib.request.urlopen(req,timeout=45) as r:return r.status,r.headers,r.read()
 except urllib.error.HTTPError as e:return e.code,e.headers,e.read()
try:
 with tempfile.TemporaryDirectory() as work:
  root=pathlib.Path(work);cfg={'renderer':'cpu','layers':[{'id':'point','title':'Fixture point','kind':'postgis','dsn_env':'RETRY_TEST_DSN','table':'map_tile_test.places','geometry_column':'geom','style':{'point':[1,0,0,1],'radius':6}}]}
  (root/'config.json').write_text(json.dumps(cfg))
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
  env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_PATTERNS_DIR=str(root/'patterns'),MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0',MAP_POSTGIS_POOL='0',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json',RETRY_TEST_DSN=bad_dsn)
  with (root/'server.log').open('wb') as log:
   proc=subprocess.Popen([str(binary)],cwd=repo,env=env,stdout=log,stderr=subprocess.STDOUT)
   try:
    for _ in range(150):
     try:
      if call(base,'/healthz')[0]==200:break
     except OSError:pass
     assert proc.poll() is None,'renderer exited';time.sleep(.1)
    else:raise AssertionError('renderer readiness')
    p='/composite/0/0/0.png';body={'layers':[{'id':'point'}],'renderer':'cpu','recover_sources':True,'fresh':True}
    # No extra metadata requests occur on startup in a legacy configured source.
    code,h,b=call(base,p,'POST',body);assert code==200 and 'X-Map-Partial' not in h,'transient startup failure should recover inside same render';assert Image.open(io.BytesIO(b)).convert('RGBA').getchannel('A').getextrema()[1]>0
    assert proxy.count==2,f'one initial plus one retry expected, observed {proxy.count}'
    first_id=int(h['X-Map-Request-Id'])
    with proxy.lock:proxy.drop=5
    code,h,b=call(base,p,'POST',body);assert code==200 and h['X-Map-Partial']=='true';assert proxy.count==4,'permanent outage must be capped at two attempts'
    code,_,data=call(base,'/diagnostics/'+h['X-Map-Diagnostic']);assert code==200 and json.loads(data)['issues'][0]['code']=='connection_unavailable'
    assert call(base,p+'?layers=point&renderer=cpu')[0]>=400;assert proxy.count==6,'strict path is bounded too'
    with proxy.lock:proxy.drop=0
    code,h,b=call(base,p,'POST',body);assert code==200 and 'X-Map-Partial' not in h and proxy.count==7
    print('POSTGIS CONNECT RETRY PASS: one dropped startup restored, two-attempt cap during outage for partial and strict, next request healthy without restart')
   finally:proc.terminate();proc.wait(timeout=10)
  raw=(root/'server.log').read_text()
  assert all(s not in raw for s in ('password=','dbname=','SELECT ',bad_dsn))
  events=[json.loads(line) for line in raw.splitlines() if line.strip()]
  assert any(e.get('target')=='map_observability' and e['fields'].get('request_id')==first_id and e['fields'].get('stage')=='postgis_connect_retry' and e['fields'].get('outcome')=='ok' for e in events)
  print('POSTGIS RETRY TELEMETRY PASS: fixed stage and outcome, same request ID, no DSN/SQL')
finally:proxy.shutdown();proxy.server_close()
