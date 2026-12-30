"""Actual renderer + two configured PostGIS connections; one loopback route
starts unavailable then recovers. No production data, no SQL credentials logged.
Run from the existing disposable PostGIS CI fixture.
"""
import copy,io,json,math,os,pathlib,re,select,socket,socketserver,subprocess,sys,tempfile,threading,time,urllib.error,urllib.parse,urllib.request,zipfile
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();out=pathlib.Path(sys.argv[2]).resolve();repo=pathlib.Path(__file__).resolve().parents[1]
dsn=os.environ['MAP_TILE_TEST_POSTGIS_DSN'];second_dsn=os.environ.get('MAP_TILE_TEST_DIAGNOSTICS_SECOND_DSN',dsn);assert 'host=127.0.0.1' in dsn and 'host=127.0.0.1' in second_dsn
port_match=re.search(r'\bport=(\d+)\b',second_dsn);assert port_match;upstream=int(port_match.group(1))
def free_port():
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));return sock.getsockname()[1]
proxy_port=free_port();bad_dsn=second_dsn[:port_match.start(1)]+str(proxy_port)+second_dsn[port_match.end(1):]
class ProxyHandler(socketserver.BaseRequestHandler):
 def handle(self):
  # This is an ephemeral loopback transport only. Forward bytes without logs.
  try:
   with socket.create_connection(('127.0.0.1',upstream),timeout=10) as dst:
    self.request.settimeout(10);dst.settimeout(10)
    while True:
     ready,_,_=select.select([self.request,dst],[],[],30)
     if not ready:return
     for src in ready:
      data=src.recv(65536)
      if not data:return
      (dst if src is self.request else self.request).sendall(data)
  except OSError:return
class Proxy(socketserver.ThreadingTCPServer):allow_reuse_address=True;daemon_threads=True

def call(base,path,method='GET',body=None):
 req=urllib.request.Request(base+path,method=method,data=json.dumps(body).encode() if body is not None else None,headers={'Content-Type':'application/json'})
 try:
  with urllib.request.urlopen(req,timeout=65) as r:return r.status,r.headers,r.read()
 except urllib.error.HTTPError as e:return e.code,e.headers,e.read()
def ok(base,path,method='GET',body=None):
 code,h,b=call(base,path,method,body);assert code==200,(path,code,b[:250]);return h,b
def png(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
def tile_at(lon,lat,z):n=2**z;return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)*n/2)
lon,lat,z=37.6,55.7,14;x,y=tile_at(lon,lat,z);n=2**z;half=20037508.342789244;span=2*half/n
bbox=[-half+x*span,half-(y+1)*span,-half+(x+1)*span,half-y*span]
def path(prefix='',zoom=z,col=x,row=y):return f'{prefix}/composite/{zoom}/{col}/{row}.png'
def post(ids,**options):return {'layers':[{'id':i} for i in ids],'renderer':'cpu','recover_sources':True,**options}
def geo_polygon(a,b,c,d):return {'type':'FeatureCollection','features':[{'type':'Feature','properties':{'name':'Public fixture'},'geometry':{'type':'Polygon','coordinates':[[[a,b],[c,b],[c,d],[a,d],[a,b]]]}}]}
base_style={'fill':[0,1,0,1],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0,'generalize':False}
point_style={**base_style,'fill':[0,0,0,0],'point':[0,0,1,1],'radius':6}
def node(id,title,source,style,**kw):return {'kind':'layer','id':id,'title':title,'source_id':source,'style':style,**kw}
def table(id,table):return {'id':id,'schema':'map_tile_test','table':table,'geometry_column':'geom'}
def catalog(id,env,tables):return {'id':id,'title':id,'dsn_env':env,'tables':tables}
with tempfile.TemporaryDirectory() as work:
 root=pathlib.Path(work);(root/'bg.geojson').write_text(json.dumps(geo_polygon(37,55,38,56)));(root/'fg.geojson').write_text(json.dumps(geo_polygon(37.59,55.69,37.61,55.71)))
 cfg={'renderer':'cpu','view':{'lon':lon,'lat':lat,'zoom':z},'layers':[{'id':'bg','title':'Ground','kind':'geojson','path':'bg.geojson','style':base_style},{'id':'fg','title':'Foreground','kind':'geojson','path':'fg.geojson','style':{**base_style,'fill':[1,1,0,1]}}], 'catalog':{'sources':[catalog('healthy-db','MAP_TILE_TEST_POSTGIS_DSN',[table('places','places'),table('missing','definitely_missing_diagnostics_table'),table('restricted','restricted_diagnostics'),table('cap','wkb_dense')]),catalog('offline-db','MAP_TILE_TEST_BAD_DSN',[table('places','places')])],'trees':[]}}
 (root/'config.json').write_text(json.dumps(cfg));port=free_port();base=f'http://127.0.0.1:{port}';env=dict(os.environ,MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_PATTERNS_DIR=str(root/'patterns'),MAP_WEB_DIST=str(repo/'web/dist'),MAP_AI_ENABLE='0',MAP_TILE_TEST_BAD_DSN=bad_dsn)
 sources=[{'kind':'configured','id':'bg','layer_id':'bg'},{'kind':'configured','id':'fg','layer_id':'fg'},{'kind':'catalog','id':'good','source_id':'healthy-db','table_id':'places'},{'kind':'catalog','id':'offline','source_id':'offline-db','table_id':'places'},{'kind':'catalog','id':'missing','source_id':'healthy-db','table_id':'missing'},{'kind':'catalog','id':'restricted','source_id':'healthy-db','table_id':'restricted'},{'kind':'catalog','id':'cap','source_id':'healthy-db','table_id':'cap'}]
 mask={**base_style,'fill':[1,0,1,1],'spatial_mask':{'sources':[{'layer_id':'offline','buffer_m':100}],'invert':True,'inside_fill':[1,0,1,1]}}
 nodes=[node('bg','Ground','bg',base_style),node('offline','Offline points','offline',point_style),node('fg','Foreground','fg',{**base_style,'fill':[1,1,0,1]}),node('good','Good points','good',point_style,filter={'op':'eq','column':'id','value':'A'}),node('bad-filter','Bad filter','good',point_style,filter={'op':'eq','column':'column_removed_from_table','value':'x'}),node('bad-table','Missing table','missing',point_style),node('masked','Masked target','bg',mask)]
 draft={'title':'Diagnostics API','view':{'lon':lon,'lat':lat,'zoom':z},'sources':sources,'nodes':nodes}
 log=root/'server.log';proxy=None
 with log.open('wb') as stream:
  proc=subprocess.Popen([str(binary)],cwd=repo,env=env,stdout=stream,stderr=subprocess.STDOUT)
  try:
   for _ in range(150):
    try:
     if call(base,'/healthz')[0]==200:break
    except OSError:pass
    if proc.poll() is not None:raise AssertionError('renderer exited')
    time.sleep(.15)
   else:raise AssertionError('renderer readiness')
   p='/api/projects/diagnostics-api';other='/api/projects/diagnostics-other';browser='/api/projects/diagnostics-browser'
   for prefix in [p,other,browser]:ok(base,prefix,'POST',{'title':prefix.split('/')[-1],'clone_configured':False})
   ok(base,p,'PUT',draft);ok(base,other,'PUT',draft)
   all_ids=[i['id'] for i in nodes];valid=['bg','fg','good']
   def partial(prefix,ids,**kw):
    h,b=ok(base,path(prefix),'POST',post(ids,**kw));assert h.get('X-Map-Partial')=='true' and h.get('Cache-Control')=='no-store' and h.get('X-Map-Cache')!='HIT';receipt=h.get('X-Map-Diagnostic');assert re.fullmatch('[0-9a-f]{32}',receipt or ''),h
    rh,raw=ok(base,prefix+'/diagnostics/'+receipt);assert rh.get('Cache-Control')=='no-store';assert all(secret.encode() not in raw for secret in ['password=','dbname=','SELECT ','column_removed_from_table','definitely_missing_diagnostics_table']);return b,receipt,json.loads(raw)
   original=ok(base,path(p)+'?layers='+','.join(valid)+'&renderer=cpu')[1]
   # An ordinary external PostGIS source without verified immutable revision
   # must not reuse a completed PNG. Both tolerant and explicit fresh requests
   # still return exactly the same complete image and perform actual SQL.
   before=json.loads(ok(base,p+'/healthz')[1])['postgis_source']['queries_started']
   h,b=ok(base,path(p),'POST',post(valid));assert h.get('X-Map-Cache')=='MISS' and b==original
   after_complete=json.loads(ok(base,p+'/healthz')[1])['postgis_source']['queries_started'];assert after_complete>before,(before,after_complete)
   before=after_complete
   h,b=ok(base,path(p),'POST',post(valid,fresh=True));assert h.get('X-Map-Cache')=='MISS' and b==original and h.get('X-Map-Partial')!='true'
   after=json.loads(ok(base,p+'/healthz')[1])['postgis_source']['queries_started'];assert after>before,(before,after)
   b,receipt,r=partial(p,all_ids);assert png(b).tobytes()==png(original).tobytes(),'healthy layer order/opacity changed or failed mask leaked'
   assert r['requested']==7 and r['rendered']==3 and not r['all_failed'];issues={i['layer_id']:i for i in r['issues']};assert set(issues)=={'offline','bad-filter','bad-table','masked'}
   assert issues['offline']['source_alias']=='offline-db' and issues['offline']['code']=='connection_unavailable';assert issues['bad-filter']['code']=='invalid_filter';assert issues['bad-table']['code']=='missing_relation';assert issues['masked']['mask_source_id']=='offline';assert issues['masked']['source_alias']=='offline-db'
   assert call(base,other+'/diagnostics/'+receipt)[0]==404
   b2,receipt2,_=partial(p,all_ids);assert b2==b and receipt2!=receipt
   assert call(base,path(p)+'?layers='+','.join(all_ids)+'&renderer=cpu')[0]>=400,'partial PNG entered strict internal cache'
   strict_wms=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.3.0',REQUEST='GetMap',CRS='EPSG:3857',BBOX=','.join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS=','.join(all_ids),STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',renderer='cpu'))
   assert call(base,p+'/wms?'+strict_wms)[0]>=400
   export={'zoom':z,'tile_range':{'x_min':x,'x_max':x,'y_min':y,'y_max':y},'layers':[{'id':i} for i in all_ids],'renderer':'cpu','shared_declutter':{'buffer':4,'priorities':list(range(len(all_ids)))}}
   code,h,zip_bytes=call(base,p+'/exports/xyz','POST',export)
   # Existing streaming ZIP protocol can report a failed tile in its manifest;
   # it must NEVER write a recover-source PNG or claim a complete archive.
   if code==200:
    with zipfile.ZipFile(io.BytesIO(zip_bytes)) as a:
     m=json.loads(a.read('manifest.json'));assert m['complete'] is False and m['written_tiles']==0 and not any(i.endswith('.png') for i in a.namelist())
   else:assert code>=400
   b,_,r=partial(p,['offline','bad-filter']);assert r['all_failed'] and r['rendered']==0 and png(b).getchannel('A').getextrema()==(0,0)
   h,b=ok(base,path(p,zoom=z,col=0,row=0),'POST',post(['good']));assert h.get('X-Map-Partial')!='true' and png(b).getchannel('A').getextrema()==(0,0)
   assert call(base,path(p),'POST',post(['unknown']))[0]==400
   assert call(base,path(p),'POST',{'layers':[{'id':'good','style':{'radius':-1}}],'recover_sources':True})[0] in (400,422)
   # A configured existing table without SELECT permission is a security
   # failure, not a missing-layer error that may be silently omitted.
   restricted=copy.deepcopy(draft);restricted['nodes']=[node('restricted','Restricted','restricted',point_style)];ok(base,other,'PUT',restricted)
   assert call(base,path(other),'POST',post(['restricted']))[0]>=400
   # The expanded ordinary render cap is 100,000, not the old 20,000.
   # Use the deliberately pathological 100,001-row fixture for this receipt.
   cap=copy.deepcopy(draft);cap['nodes']=[node('cap','Feature budget','cap',point_style)];ok(base,other,'PUT',cap)
   cx,cy=tile_at(37.25,50.25,4);h,_=ok(base,path(other,zoom=4,col=cx,row=cy),'POST',post(['cap']));assert h.get('X-Map-Partial')=='true';r=json.loads(ok(base,other+'/diagnostics/'+h['X-Map-Diagnostic'])[1]);assert r['issues'][0]['code']=='feature_budget'
   # Browser fixture has exactly the one bad connection and dependent mask.
   ui=copy.deepcopy(draft);ui['title']='Diagnostics browser';ui['nodes']=[i for i in ui['nodes'] if i['id'] in ['bg','fg','good','offline','masked']];ok(base,browser,'PUT',ui)
   out.mkdir(parents=True,exist_ok=True);start=root/'start-proxy';ready=root/'proxy-ready'
   bp=subprocess.Popen(['node',str(repo/'tests/partial_composite_browser_smoke.mjs'),base,str(out),str(start),str(ready)])
   deadline=time.monotonic()+120
   try:
    while bp.poll() is None and time.monotonic()<deadline:
     if start.exists() and proxy is None:
      proxy=Proxy(('127.0.0.1',proxy_port),ProxyHandler);threading.Thread(target=proxy.serve_forever,daemon=True).start();ready.write_text('ready')
     time.sleep(.1)
    assert bp.poll()==0,'diagnostics browser/retry failed';assert proxy is not None,'browser never requested actual connection recovery'
   finally:
    if bp.poll() is None:bp.terminate();bp.wait(5)
   fixed=copy.deepcopy(draft);fixed['nodes']=[i for i in fixed['nodes'] if i['id']!='bad-table'];next(i for i in fixed['nodes'] if i['id']=='bad-filter')['filter']={'op':'eq','column':'id','value':'A'};ok(base,p,'PUT',fixed)
   assert call(base,p+'/diagnostics/'+receipt)[0]==404,'stale snapshot diagnostics persisted after activation'
   h,b=ok(base,path(p),'POST',post([n['id'] for n in fixed['nodes']],fresh=True));assert h.get('X-Map-Partial')!='true' and png(b).getchannel('A').getextrema()[1]==255
   print('PARTIAL COMPOSITE PASS: two configured PostGIS connections, unavailable source + typed filter + missing table + dependency mask omitted; same exact healthy PNG, no partial cache, all-failed and empty distinction, strict WMS/ZIP and denied relation, scoped receipts, feature cap, recovered source without import')
  except Exception:
   # Safe server messages only: never print fixture credentials. Log may
   # contain unrelated driver diagnostics, so do not dump it here.
   raise
  finally:
   if proxy is not None:proxy.shutdown();proxy.server_close()
   proc.terminate();proc.wait(timeout=10)
