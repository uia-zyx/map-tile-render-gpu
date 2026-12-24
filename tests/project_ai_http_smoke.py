#!/usr/bin/env python3
"""Actual renderer + deterministic loopback AI, whole-project preview; optional real read-only PostGIS fixture.
No external model, credentials from fixture only, no live database mutation.
"""
import json, os, pathlib, socket, subprocess, sys, tempfile, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.request import Request, urlopen
from urllib.error import HTTPError
binary=pathlib.Path(sys.argv[1]).resolve();seen=[];malformed=False
style={'fill':[.2,.3,.1,.9],'stroke':[.15,.22,.11,1],'width':2.5,'point':[.5,.4,.2,.9],'radius':4,'generalize':False}
class Provider(BaseHTTPRequestHandler):
 def do_POST(self):
  b=json.loads(self.rfile.read(int(self.headers['content-length'])));data=json.loads(b['messages'][1]['content']);seen.append(data)
  aliases=data['target_aliases'];out={'reply':'Coherent map fixture.','proposals':[{'layer':a,'style':style if a==aliases[0] else None,'visible':None,'opacity':None} for a in aliases]}
  if malformed:out['proposals'].pop()
  body=json.dumps({'choices':[{'finish_reason':'stop','message':{'role':'assistant','content':json.dumps(out)}}]}).encode()
  self.send_response(200);self.send_header('Content-type','application/json');self.send_header('Content-length',str(len(body)));self.end_headers();self.wfile.write(body)
 def log_message(self,*a):pass
provider=ThreadingHTTPServer(('127.0.0.1',0),Provider);threading.Thread(target=provider.serve_forever,daemon=True).start()
try:
 with tempfile.TemporaryDirectory() as work:
  root=pathlib.Path(work);(root/'private.geojson').write_text(json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','properties':{'secret_value':'NEVER_SEND_VALUE'},'geometry':{'type':'Point','coordinates':[1,1]}}]}))
  cfg={'renderer':'cpu','layers':[{'id':'private-layer-'+str(i),'title':'Layer '+str(i),'kind':'geojson','path':'private.geojson'} for i in range(10)]}
  real_db=bool(os.getenv('MAP_TILE_TEST_POSTGIS_DSN'))
  if real_db:
   cfg['catalog']={'sources':[{'id':'db-private-id','title':'Fixture DB','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':'private-places-id','schema':'map_tile_test','table':'places','geometry_column':'geom'}]}],'trees':[{'source_id':'db-private-id','table_id':'private-places-id','nodes':[{'kind':'layer','layer_id':'db-private-layer'}]}]}
   cfg['layers'].append({'id':'db-private-layer','title':'Places','kind':'postgis'})
  (root/'config.json').write_text(json.dumps(cfg))
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_AI_')};env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_AI_ENABLE='1',MAP_AI_AGENT='1',MAP_AI_ALLOW_HTTP='1',MAP_AI_BASE_URL=f'http://127.0.0.1:{provider.server_port}/v1',MAP_AI_API_KEY='fixture-only-not-secret',MAP_AI_MODEL='fixture',MAP_AI_REQUESTS_PER_MINUTE='20')
  proc=subprocess.Popen([str(binary)],env=env,cwd=root,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
  try:
   def call(path,payload=None,method=None,headers=None):
    req=Request(base+path,data=None if payload is None else json.dumps(payload).encode(),method=method,headers={'Content-Type':'application/json',**(headers or {})})
    try:
     with urlopen(req,timeout=60) as r:return r.status,json.load(r)
    except HTTPError as e:return e.code,json.loads(e.read())
   for _ in range(120):
    try:
     if call('/healthz')[0]==200:break
    except OSError:time.sleep(.2)
   else:raise RuntimeError('server not ready')
   code,created=call('/api/projects/p',{'title':'Project'},'POST');assert code==200,created
   code,active=call('/api/projects/p');assert code==200,active
   endpoint='/api/projects/p/ai/project-style';code,layers=call('/api/projects/p/layers');assert code==200
   ids=[l['id'] for l in layers];assert len(ids)==len(cfg['layers']),(ids,cfg)
   _,settings=call('/ai/settings');provider_info=settings['configured']
   req={'message':'One coherent map','layer_ids':ids,'batch':0,'snapshot':None,'expected_router':provider_info['router'],'expected_model':provider_info['model'],'consent':True,'inspect_database':real_db}
   assert call(endpoint,{**req,'consent':False})[0]==403
   assert call(endpoint,req,headers={'Sec-Fetch-Site':'cross-site'})[0]==403
   assert call(endpoint,{**req,'expected_model':'other'})[0]==409
   assert call(endpoint,{**req,'layer_ids':ids[:-1]})[0]==409
   assert call(endpoint,{**req,'batch':1})[0]==409
   assert not seen,seen
   code,a=call(endpoint,req);assert code==200 and a['preview_only'] and a['coverage']==ids[:8] and a['batch_count']==2,(code,a)
   code,b=call(endpoint,{**req,'batch':1,'snapshot':a['snapshot']});assert code==200 and b['coverage']==ids[8:] and b['snapshot']==a['snapshot'],(code,b)
   assert len(seen)==2 and all(len(d['whole_map'])==len(ids) for d in seen)
   assert seen[0]['target_aliases']==['L'+str(i) for i in range(1,9)]
   assert seen[1]['target_aliases']==['L'+str(i) for i in range(9,len(ids)+1)]
   for d in seen:
    serialized=json.dumps(d);assert 'NEVER_SEND_VALUE' not in serialized and 'private.geojson' not in serialized and 'private-layer-' not in serialized and 'db-private-id' not in serialized and 'map_tile_test' not in serialized and 'fixture-only-not-secret' not in serialized
   if real_db:
    assert b['database_metadata']==[{'layer_id':'db-private-layer','available':True}],b
    meta=seen[1]['schema_metadata'];assert meta[0]['metadata']['rows_read'] is False and {'name':'id','kind':'text'} in meta[0]['metadata']['columns'],meta
   assert call('/api/projects/p')[1]==active and call('/api/projects/p/layers')[1]==layers
   malformed=True;assert call(endpoint,req)[0]==502;malformed=False
   draft=active['active'];draft['nodes'][0]['opacity']=.7
   assert call('/api/projects/p',draft,'PUT')[0]==200
   assert call(endpoint,{**req,'batch':1,'snapshot':a['snapshot']})[0]==409
   assert len(seen)==3
   print('PASS: actual scoped project AI, two complete batches, alias-only data, no mutation, consent/provider/stale checks'+(', real PostGIS schema metadata' if real_db else ', no PostGIS fixture available'))
  finally:
   proc.terminate();proc.wait(timeout=10)
   if proc.returncode not in (0,-15):print(proc.stderr.read().decode(errors='replace')[-1000:])
finally:provider.shutdown();provider.server_close()
