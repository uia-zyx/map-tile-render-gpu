#!/usr/bin/env python3
"""Actual project-scoped GIS tools with a loopback mock; no paid/external calls."""
import json,os,pathlib,socket,subprocess,sys,tempfile,threading,time
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from urllib.request import Request,urlopen
from urllib.error import HTTPError
binary=pathlib.Path(sys.argv[1]).resolve();config=pathlib.Path(sys.argv[2]).resolve();seen=[]
def decision(action,layer=None,columns=None,reply='',filter_json=None):
 return {'action':action,'layer':layer,'columns':columns or [],'filter_json':filter_json,'limit':10,'reply':reply}
class Provider(BaseHTTPRequestHandler):
 def do_POST(self):
  b=json.loads(self.rfile.read(int(self.headers['content-length'])))
  assert 'max_completion_tokens' not in b and 'max_tokens' not in b
  assert b['reasoning_effort']=='high' and b['store'] is False
  data=json.loads(b['messages'][1]['content']);seen.append((b,data))
  assert 'fixture-only-not-secret' not in json.dumps(b) # write-only authorization
  assert 'private-vector-secret' not in json.dumps(data)
  assert '/assets/' not in json.dumps(data) and '/etc/passwd' not in json.dumps(data)
  msg=data['message'];obs=data['observations'];n=len(obs)
  if msg=='Inspect actual layer':
   if not n:out=decision('map_info','L1')
   else:
    assert obs[0]['tool']=='map_info' and obs[0]['result']['metadata']['feature_count']>0
    out=decision('finish',reply='Observed real map metadata.')
  elif msg=='Analyze selected uploaded files':
   assert 'Benign GIS reference' in data['reference_text']
   assert data['approved_sample_columns']==['category']
   if n==0:out=decision('list_layers')
   elif n==1:
    assert len(obs[0]['result']['layers'])==2
    out=decision('describe','L1')
   elif n==2:
    assert obs[1]['result']['geometry']['feature_count']==2
    assert any(v['name']=='category' for v in obs[1]['result']['fields'])
    out=decision('sample','L1',['category'])
   elif n==3:
    assert obs[2]['result']['columns']==['category']
    assert sorted(row[0] for row in obs[2]['result']['rows'])==['park','road']
    assert obs[2]['result']['coordinates_returned'] is False
    out=decision('describe','L2')
   else:
    meta=obs[3]['result']
    assert meta['driver']=='GTiff' and meta['width']==8 and meta['height']==8,meta
    assert meta['band_count']==3 and meta['bands'][0]['nodata']==0,meta
    assert len(meta['bounds_wgs84'])==4 and all(abs(x-y)<1e-6 for x,y in zip(meta['bounds_wgs84'],[-30,-30,30,30])),meta
    assert meta['pixels_read'] is False
    out=decision('finish',reply='Observed vector schema, approved scalar samples, TIFF metadata, and parsed reference.')
  elif msg=='Request values without consent':
   if not n:out=decision('sample','L1',['category'])
   else:
    assert 'consent' in obs[0]['result']['error'] and 'rows' not in obs[0]['result']
    out=decision('finish',reply='No values disclosed.')
  elif msg=='Probe hidden column':
   if not n:out=decision('sample','L1',['category'],filter_json=json.dumps({'op':'is_not_null','column':'secret'}))
   else:
    assert 'predicates require explicitly approved' in obs[0]['result']['error'] and 'rows' not in obs[0]['result']
    out=decision('finish',reply='Hidden predicate rejected.')
  elif msg=='Unselected alias':
   if not n:out=decision('describe','L2')
   else:
    assert 'unselected' in obs[0]['result']['error']
    out=decision('finish',reply='Unselected layer inaccessible.')
  elif msg=='Repeat tool':
   out=decision('map_info','L1')
  elif msg=='Long response':
   out=decision('finish',reply='x'*12000)
  else:raise AssertionError(msg)
  body=json.dumps({'choices':[{'finish_reason':'stop','message':{'role':'assistant','content':json.dumps(out)}}]}).encode()
  self.send_response(200);self.send_header('Content-type','application/json');self.send_header('Content-length',str(len(body)));self.end_headers();self.wfile.write(body)
 def log_message(self,*a):pass

def generated_pdf():
 stream=b"BT /F1 14 Tf 50 100 Td (Benign GIS reference) Tj ET\n"
 objects=[b"<< /Type /Catalog /Pages 2 0 R >>",b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
  b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 240 180] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
  b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",b"<< /Length %d >>\nstream\n"%len(stream)+stream+b"endstream"]
 pdf=b"%PDF-1.4\n";offsets=[]
 for i,obj in enumerate(objects,1):
  offsets.append(len(pdf));pdf+=b"%d 0 obj\n"%i+obj+b"\nendobj\n"
 xref=len(pdf);pdf+=b"xref\n0 6\n0000000000 65535 f \n"+b"".join(b"%010d 00000 n \n"%o for o in offsets)
 return pdf+b"trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n"%xref

provider=ThreadingHTTPServer(('127.0.0.1',0),Provider);threading.Thread(target=provider.serve_forever,daemon=True).start()
with tempfile.TemporaryDirectory() as work:
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')};env.update(
  MAP_CONFIG=str(config),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=work,
  MAP_AI_ENABLE='1',MAP_AI_AGENT='1',MAP_AI_ALLOW_HTTP='1',MAP_AI_BASE_URL=f'http://127.0.0.1:{provider.server_port}/v1',
  MAP_AI_API_KEY='fixture-only-not-secret',MAP_AI_MODEL='fixture',MAP_AI_AGENT_MODELS='long-fixture=1000000',
  MAP_AI_REQUESTS_PER_MINUTE='30',MAP_AI_MAX_COMPLETION_TOKENS='auto',MAP_AI_REASONING_EFFORT='high',
  MAP_AI_AGENT_COLUMNS='category,name',MAP_AI_AGENT_MAX_STEPS='8')
 proc=subprocess.Popen([str(binary)],env=env,cwd=config.parent,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
 try:
  def call(path,payload=None,headers=None,raw=None,method=None):
   body=raw if raw is not None else (None if payload is None else json.dumps(payload).encode())
   req=Request(base+path,data=body,method=method,headers={'Content-Type':'application/json',**(headers or {})})
   try:
    with urlopen(req,timeout=90) as r:return r.status,json.load(r)
   except HTTPError as e:return e.code,json.loads(e.read())
  def ok(path,payload=None,**kwargs):
   rc,out=call(path,payload,**kwargs);assert rc==200,(path,rc,out);return out
  for _ in range(100):
   try:rc,st=call('/ai/agent/status');break
   except OSError:time.sleep(.2)
  else:raise RuntimeError('server not ready')
  assert rc==200 and st['enabled'] and st['max_steps']==8 and st['max_layers']==128
  assert any(m['declared_context_tokens']==1000000 for m in st['models']),st
  _,layers=call('/layers');id=next(l['id'] for l in layers if l['kind']=='geojson')
  req={'model':'long-fixture','expected_router':st['router'],'message':'Inspect actual layer','context':'description '*3000,'layers':[id],'consent':True}
  assert call('/ai/agent',{**req,'consent':False})[0]==403
  assert call('/ai/agent',{**req,'expected_router':None})[0]==403
  assert call('/ai/agent',{**req,'model':'not-allowed'})[0]==400
  assert call('/ai/agent',{**req,'model':'fixture'})[0]==413
  assert call('/ai/agent',req,{'Sec-Fetch-Site':'cross-site'})[0]==403
  assert not seen
  out=ok('/ai/agent',req);assert out['complete'] and out['read_only'] and len(out['trace'])==1,out
  assert len(seen)==2 and all(b['model']=='long-fixture' for b,_ in seen)
  assert call('/layers')[1]==layers
  # The real local PDF parser does not call the provider. Explicit approval
  # of its extracted text is separate from the selected source consent.
  before=len(seen)
  pdf=ok('/ai/reference/pdf',raw=generated_pdf(),headers={'Content-Type':'application/pdf'},method='POST')
  assert 'Benign GIS reference' in pdf['text'] and pdf['sent_to_model'] is False
  assert len(seen)==before
  for project in ('alpha','beta'):
   ok('/api/projects/'+project,{'title':project,'clone_configured':False})
  geo={'type':'FeatureCollection','features':[
   {'type':'Feature','properties':{'category':'road','secret':'private-vector-secret'},'geometry':{'type':'Point','coordinates':[1,1]}},
   {'type':'Feature','properties':{'category':'park','secret':'private-vector-secret'},'geometry':{'type':'Point','coordinates':[2,2]}}]}
  vector=ok('/api/projects/alpha/assets/import?name=selected.geojson',raw=json.dumps(geo).encode(),headers={'Content-Type':'application/octet-stream'},method='POST')
  tif=pathlib.Path(work)/'fixture.tif'
  subprocess.run(['gdal_create','-of','GTiff','-ot','Byte','-outsize','8','8','-bands','3','-burn','20','-burn','80','-burn','160','-a_nodata','0','-a_srs','EPSG:4326','-a_ullr','-30','30','30','-30',str(tif)],check=True)
  raster=ok('/api/projects/alpha/assets/import?name=selected.tif',raw=tif.read_bytes(),headers={'Content-Type':'application/octet-stream'},method='POST')
  draft={'title':'Selected fixture','sources':[{'kind':'asset','id':'v','path':vector['path']},{'kind':'asset','id':'r','path':raster['path']}],
         'nodes':[{'kind':'layer','id':'vector','title':'Vector','source_id':'v','style':{}},{'kind':'layer','id':'raster','title':'Raster','source_id':'r','style':{}}]}
  ok('/api/projects/alpha',draft,method='PUT')
  active_before=ok('/api/projects/alpha')
  request={'model':'long-fixture','expected_router':st['router'],'message':'Analyze selected uploaded files','layers':['vector','raster'],'consent':True,
           'sample_consent':True,'sample_columns':['category'],'reference':{'text':pdf['text'],'consent':True}}
  path='/api/projects/alpha/ai/agent'
  assert call(path,{**request,'reference':{'text':pdf['text'],'consent':False}})[0]==403
  assert call(path,{**request,'sample_columns':['secret']})[0]==400
  assert call(path,{**request,'sample_consent':False})[0]==400
  assert call('/api/projects/beta/ai/agent',request)[0]==400
  assert call(path,{**request,'expected_router':'wrong-router'})[0]==409
  assert len(seen)==before
  result=ok(path,request);assert result['complete'] and len(result['trace'])==4,result
  assert result['trace'][2]['result']['rows'] and result['trace'][3]['result']['band_count']==3
  assert 'private-vector-secret' not in json.dumps(result)
  basic={'model':'long-fixture','expected_router':st['router'],'layers':['vector'],'consent':True}
  out=ok(path,{**basic,'message':'Request values without consent'});assert out['complete']
  out=ok(path,{**basic,'message':'Probe hidden column','sample_consent':True,'sample_columns':['category']});assert out['complete']
  out=ok(path,{**basic,'message':'Unselected alias'});assert out['complete']
  out=ok(path,{**basic,'message':'Repeat tool'});assert not out['complete'] and out['stop_reason']=='repeated_tool'
  out=ok(path,{'model':'long-fixture','message':'Long response'});assert out['complete'] and len(out['reply'])==12000
  assert call(path,{'model':'long-fixture','message':'Long response','context':'private context','consent':False})[0]==403
  assert ok('/api/projects/alpha')==active_before
  assert ok('/api/projects/beta/assets')['assets']==[]
  print('PASS: auto completion omitted, explicit reasoning, model/consent/destination/scope guards, actual uploaded vector schema/scalar sample and GeoTIFF metadata, local PDF reference, repeat stop, long reply, no mutations')
 finally:proc.terminate();proc.wait(timeout=10);provider.shutdown();provider.server_close()
