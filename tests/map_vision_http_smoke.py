#!/usr/bin/env python3
"""Real server, independent WMS pixel oracle, loopback-only model provider."""
import base64,concurrent.futures,contextlib,copy,io,json,os,pathlib,shutil,socket,subprocess,sys,tempfile,threading,time,urllib.parse,urllib.request,urllib.error
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();repo=pathlib.Path(__file__).resolve().parents[1];out=pathlib.Path(sys.argv[2]).resolve() if len(sys.argv)>2 else None
seen=[]
class Provider(BaseHTTPRequestHandler):
 def do_POST(self):
  b=json.loads(self.rfile.read(int(self.headers['content-length'])));seen.append(b)
  content=b['messages'][1]['content'];meta=json.loads(content[0]['text'])
  reply={'reply':'Observed real supplied map images. Reasons and comparison only.','findings':[{'scope':s,'observation':'Visible actual content at '+s} for s in meta['image_order']]}
  body=json.dumps({'choices':[{'finish_reason':'stop','message':{'role':'assistant','content':json.dumps(reply)}}]}).encode()
  self.send_response(200);self.send_header('Content-type','application/json');self.send_header('Content-length',str(len(body)));self.end_headers();self.wfile.write(body)
 def log_message(self,*a):pass
provider=ThreadingHTTPServer(('127.0.0.1',0),Provider);threading.Thread(target=provider.serve_forever,daemon=True).start()
def request(url,path,payload=None,method=None,headers=None):
 req=urllib.request.Request(url+path,data=None if payload is None else json.dumps(payload).encode(),method=method,headers={'Content-Type':'application/json',**(headers or {})})
 try:
  with urllib.request.urlopen(req,timeout=85) as r:return r.status,r.read(),dict(r.headers)
 except urllib.error.HTTPError as e:return e.code,e.read(),dict(e.headers)
def call(url,path,payload=None,method=None,headers=None):
 code,body,h=request(url,path,payload,method,headers)
 return code,json.loads(body),h
def ok(url,path,payload=None,method=None,headers=None):
 code,data,h=call(url,path,payload,method,headers);assert code==200,(path,code,data);return data,h
def point(lon,lat):return {'type':'Feature','properties':{'private_value':'never-send-properties'},'geometry':{'type':'Point','coordinates':[lon,lat]}}
def fixture(root):
 area={'type':'Feature','properties':{'secret':'never-send-properties'},'geometry':{'type':'Polygon','coordinates':[[[36,54.8],[39.2,54.8],[39.2,56.6],[36,56.6],[36,54.8]]]}}
 for name,features in [('area',[area]),('point',[point(37.6,55.7)])]:
  (root/(name+'-private.geojson')).write_text(json.dumps({'type':'FeatureCollection','features':features}))
 layers=[{'id':'private-area','title':'Private area','kind':'geojson','path':'area-private.geojson','style':{'fill':[1,0,0,1],'stroke':[.2,0,0,1],'width':2,'generalize':False}},
 {'id':'detail-dot','title':'Private detail','kind':'geojson','path':'point-private.geojson','min_zoom':7,'style':{'point':[0,0,1,1],'radius':15,'generalize':False}},
 {'id':'broken-only-detail','title':'Unavailable source','kind':'raster','path':'missing-private.tif','visible':False,'min_zoom':7},
 {'id':'busy-raster','title':'Native contention fixture','kind':'raster','path':'busy-raster.tif','visible':False}]
 Image.new('RGB',(16,16),(50,100,150)).save(root/'busy-source.png')
 subprocess.run(['gdal_translate','-q','-of','GTiff','-a_srs','EPSG:3857','-a_ullr','-20037508','20037508','20037508','-20037508',str(root/'busy-source.png'),str(root/'busy-raster.tif')],check=True)
 (root/'config.json').write_text(json.dumps({'renderer':'cpu','view':{'lon':37.6,'lat':55.7,'zoom':6},'layers':layers}))
@contextlib.contextmanager
def renderer(root,enabled,**extra):
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
 env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_WEB_DIST=str(repo/'web/dist'),MAP_AI_ENABLE='1',MAP_AI_ALLOW_HTTP='1',MAP_AI_MAP_VISION='1' if enabled else '0',MAP_AI_BASE_URL=f'http://127.0.0.1:{provider.server_port}/v1',MAP_AI_MODEL='fixture-vision',MAP_AI_API_KEY='fixture-only-not-secret',MAP_AI_REQUESTS_PER_MINUTE='20');env.update(extra)
 log=root/'server.log'
 with log.open('wb') as stream:
  proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=stream,stderr=subprocess.STDOUT)
  try:
   for _ in range(150):
    try:
     if request(base,'/healthz')[0]==200:break
    except OSError:pass
    assert proc.poll() is None;time.sleep(.1)
   else:raise RuntimeError('server not ready')
   yield base
  except BaseException:
   stream.flush();print(log.read_text(errors='replace')[-6000:],file=sys.stderr);raise
  finally:
   proc.terminate();proc.wait(timeout=10)
def preview_body(revision):return {'expected_revision':revision,'lon':37.6,'lat':55.7,'zoom':6,'layers':['private-area','detail-dot'],'priorities':[0,1],'buffer':4,'renderer':'cpu'}
def oracle(b,project,body,frame):
 q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,frame['bbox'])),WIDTH=512,HEIGHT=512,LAYERS=','.join(body['layers']),STYLES='',FORMAT='image/png',TRANSPARENT='FALSE',BGCOLOR='0xFFFFFF',DECLUTTER='shared',BUFFER=body['buffer'],PRIORITIES=','.join(map(str,body['priorities'])),RENDERER='cpu'))
 code,img,_=request(b,project+'/wms?'+q);assert code==200,(code,img[:200]);return Image.open(io.BytesIO(img)).convert('RGB')
def image(frame):return Image.open(io.BytesIO(base64.b64decode(frame['data_url'].split(',',1)[1]))).convert('RGB')
try:
 with tempfile.TemporaryDirectory() as work:
  root=pathlib.Path(work);fixture(root);p='/api/projects/vision-fixture'
  with renderer(root,False) as b:
   created,_=ok(b,p,{'title':'Private fixture','clone_configured':True},'POST');revision=created['revision']
   assert not ok(b,'/ai/settings')[0]['map_vision']
   assert call(b,p+'/ai/map-vision/preview',preview_body(revision))[0]==403
  with renderer(root,True) as b:
   active,_=ok(b,p);revision=active['revision'];body=preview_body(revision);preview_path=p+'/ai/map-vision/preview';analyze_path=p+'/ai/map-vision/analyze'
   assert ok(b,'/ai/settings')[0]['map_vision']
   assert call(b,preview_path,{**body,'layers':['detail-dot','private-area']})[0]==409
   assert call(b,preview_path,body,headers={'Sec-Fetch-Site':'cross-site'})[0]==403
   result,h=ok(b,preview_path,body);assert h.get('cache-control',h.get('Cache-Control'))=='no-store';assert result['local_only'] and not result['sent_to_model'];assert not seen
   frames=result['frames'];assert [(f['scope'],f['zoom'],f['status']) for f in frames]==[('current',6,'rendered'),('overview',5,'rendered'),('detail',7,'rendered')],[(f['scope'],f['zoom'],f['status']) for f in frames]
   for f in frames:
    native=image(f);assert native.size==(512,512) and native.tobytes()==oracle(b,p,body,f).tobytes(),f['scope']
    assert len(set(native.getdata()))>1,f['scope']
    if f['scope']=='detail':assert native.getpixel((256,256))[2]>180
   assert [image(f).tobytes() for f in frames][0]!=image(frames[1]).tobytes()
   req={'expected_revision':revision,'token':result['token'],'consent':True,'expected_router':'server_configured','expected_model':'fixture-vision','question':'Compare readability'}
   assert call(b,analyze_path,{**req,'consent':False})[0]==403
   assert call(b,analyze_path,{**req,'expected_model':'other'})[0]==409
   other='/api/projects/other-vision';o,_=ok(b,other,{'title':'Other','clone_configured':True},'POST')
   assert call(b,other+'/ai/map-vision/analyze',{**req,'expected_revision':o['revision']})[0]==409
   assert not seen
   res,_=ok(b,analyze_path,req);assert res['preview_only'] and res['sent_scopes']==['current','overview','detail'] and len(res['findings'])==3
   assert len(seen)==1;content=seen[0]['messages'][1]['content'];metadata=json.loads(content[0]['text'])
   assert [item['image_url']['url'] for item in content[1:]]==[f['data_url'] for f in frames]
   assert 'bbox' not in json.dumps(metadata).lower() and 'private-area' not in json.dumps(metadata) and 'never-send-properties' not in json.dumps(metadata) and 'fixture-only-not-secret' not in json.dumps(seen[0])
   assert seen[0]['store'] is False
   assert call(b,analyze_path,req)[0]==409 and len(seen)==1
   # Test stale, then render three views where only the detail has unavailable source.
   stale,_=ok(b,preview_path,body);draft=copy.deepcopy(active['active']);next(n for n in draft['nodes'] if n['id']=='broken-only-detail')['visible']=True
   updated,_=ok(b,p,draft,'PUT');new_revision=updated['revision'];assert new_revision!=revision
   assert call(b,analyze_path,{**req,'token':stale['token']})[0]==409
   body2={**body,'expected_revision':new_revision,'layers':body['layers']+['broken-only-detail'],'priorities':[0,1,2]}
   partial,_=ok(b,preview_path,body2);failed=next(f for f in partial['frames'] if f['scope']=='detail');assert failed['status']=='render_failed' and failed['data_url'] is None and failed['busy_retries']==0,failed
   assert [f['scope'] for f in partial['frames'] if f['data_url']]==['current','overview']
   res,_=ok(b,analyze_path,{**req,'token':partial['token'],'expected_revision':new_revision});assert res['sent_scopes']==['current','overview'] and len(seen)==2
   meta=json.loads(seen[-1]['messages'][1]['content'][0]['text']);assert meta['views'][2]['status']=='render_failed' and len(seen[-1]['messages'][1]['content'])==3
   # Restore visible saved layers for actual Studio browser fixture.
   next(n for n in draft['nodes'] if n['id']=='broken-only-detail')['visible']=False;ok(b,p,draft,'PUT')
   if out:
    subprocess.run(['node',str(repo/'tests/map_vision_browser_smoke.mjs'),b,str(out)],check=True,timeout=150)
    assert len(seen)==3,'browser must send one consented provider request'
   print('MAP VISION PASS: native same-center WMS pixels at three zooms, explicit per-view failure, project/revision/provider/consent/replay guards, exact reviewed mock image bytes and no path/coordinate metadata')
  # Deterministic native semaphore contention, using a fixture-only gate around
  # the real GDAL process. The ordinary WMS retains its single bounded slot;
  # no AI image is synthesized, and the preview retries busy without dispatch.
  bindir=root/'fixture-bin';bindir.mkdir();real=shutil.which('gdalwarp');assert real
  wrapper=bindir/'gdalwarp'
  wrapper.write_text('#!/bin/sh\nfor arg in "$@"; do\n case "$arg" in\n */busy-raster.tif|busy-raster.tif) touch "$MAP_TEST_VISION_DIR/busy.started"; while [ ! -f "$MAP_TEST_VISION_DIR/busy.release" ]; do sleep 0.02; done;;\n esac\ndone\nexec '+real+' "$@"\n');wrapper.chmod(0o755)
  with renderer(root,True,MAP_RENDER_MAX_ACTIVE='1',PATH=str(bindir)+':'+os.environ['PATH'],MAP_TEST_VISION_DIR=str(root)) as b:
   active,_=ok(b,p);body=preview_body(active['revision']);previous=len(seen)
   busy_q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX='4100000,7400000,4300000,7600000',WIDTH=256,HEIGHT=256,LAYERS='busy-raster',STYLES='',FORMAT='image/png',TRANSPARENT='FALSE',RENDERER='cpu'))
   with concurrent.futures.ThreadPoolExecutor(2) as pool:
    wms=pool.submit(request,b,'/wms?'+busy_q)
    try:
     end=time.monotonic()+10
     while not (root/'busy.started').exists() and time.monotonic()<end:time.sleep(.02)
     assert (root/'busy.started').exists() and not wms.done(),'real WMS must hold the shared slot'
     preview=pool.submit(ok,b,p+'/ai/map-vision/preview',body)
     time.sleep(.45)
     assert not wms.done(),'visual preview may not interrupt the ordinary WMS'
    finally:(root/'busy.release').touch()
    status,png,_=wms.result(timeout=15);assert status==200 and Image.open(io.BytesIO(png)).size==(256,256)
    recovered,_=preview.result(timeout=65)
   assert recovered['frames'][0]['busy_retries']>=1,recovered['frames'][0]['busy_retries']
   assert all(f['status']=='rendered' and image(f).tobytes()==oracle(b,p,body,f).tobytes() for f in recovered['frames'])
   assert len(seen)==previous,'local visual preview never dispatches a model request'
   print('MAP VISION BUSY RECOVERY PASS: real native GDAL WMS retained single shared slot, preview retried bounded busy and all three native WMS images matched')
finally:provider.shutdown();provider.server_close()
