"""Actual built UI + local HTTP statuses. Deterministic fixtures; no real source DB."""
import collections,http.server,io,json,pathlib,re,subprocess,sys,threading,urllib.parse
from PIL import Image
import react_update_depth_mock as base
ROOT=pathlib.Path(__file__).resolve().parents[1]
MODES={'filter':(422,'invalid_filter','validate_style',False),'timeout':(504,'query_timeout','vector_source',True),'connection':(503,'connection_unavailable','source',True),'fatal':(500,'internal_error','geometry',False),'unknown':(500,'unknown_private_code','raw_sql_stage',True)}
requests=collections.Counter(); cross_scenarios=[]; mode='filter'; lock=threading.Lock()
admission_requests=collections.Counter()
colors={14:(27,96,164),15:(197,74,43),16:(83,154,53)}
def solid_png(rgb):
 buf=io.BytesIO()
 Image.new('RGB',(256,256),rgb).save(buf,format='PNG')
 return buf.getvalue()
admission_png={z:solid_png(rgb) for z,rgb in colors.items()}
class H(base.H):
 def route(self,body=None):
  global mode
  p=urllib.parse.urlparse(self.path).path
  if p.startswith('/test-mode/'):
   m=p.split('/')[-1];assert m in MODES or m in ('partial','admission');mode=m;return self.send_json({'ok':True})
  if p=='/test-admission':
   with lock: counts={str(z):sum(n for (zoom,_,_),n in admission_requests.items() if z==zoom) for z in colors}
   return self.send_json(counts)
  match=re.search(r'/composite/(\d+)/(\d+)/(\d+)\.png',p)
  if match and mode=='admission':
   z,x,y=map(int,match.groups())
   if self.headers.get('X-Map-Prefetch')=='1':return self.send_json({},429)
   with lock:
    admission_requests[z,x,y]+=1
    attempt=admission_requests[z,x,y]
   if z>14 and attempt==1:
    status,code=(503,'render_queue_timeout') if z==15 else (429,'render_queue_full')
    payload=json.dumps({'code':code,'stage':'render_admission','request_id':20000+x,'retryable':True}).encode()
    self.send_response(status);self.send_header('Content-Type','application/json');self.send_header('Retry-After','2')
   else:
    payload=admission_png.get(z,admission_png[14])
    self.send_response(200);self.send_header('Content-Type','image/png')
   self.send_header('Content-Length',str(len(payload)));self.end_headers();self.wfile.write(payload);return
  if match and mode!='partial':
   selected=mode;status,code,stage,retry=MODES[selected]
   page=urllib.parse.parse_qs(urllib.parse.urlparse(self.headers.get('Referer','')).query).get('fixture',[None])[0]
   with lock:
    requests[(selected,*match.groups())]+=1
    if page!=selected:cross_scenarios.append((selected,page,*match.groups()))
   request_id=42242+status
   # Test hostile private text, false aliases and IDs: none may reach DOM.
   payload={'error':'SELECT password FROM postgres://secret','code':code,'stage':stage,'retryable':retry,'request_id':request_id,'layer_id':'minor-roads' if selected!='unknown' else 'private_secret_layer','omitted_sources':[{'layer_id':'major-roads','code':'query_timeout','source_alias':'regional','mask_source_id':'minor-roads'},{'layer_id':'private_secret_layer','code':'query_timeout','source_alias':'secret_db','mask_source_id':None}]}
   # Typed 503 must never enter legacy retry loop, even if message matches.
   if selected=='connection':payload['error']='shared renderer busy; retry'
   b=json.dumps(payload).encode();self.send_response(status);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(b)));self.send_header('X-Map-Request-Id',str(request_id));self.end_headers();self.wfile.write(b);return
  return super().route(body)
if __name__=='__main__':
 with http.server.ThreadingHTTPServer(('127.0.0.1',0),H) as server:
  worker=threading.Thread(target=server.serve_forever,daemon=True);worker.start()
  try:
   out=pathlib.Path(sys.argv[1]).resolve();out.mkdir(parents=True,exist_ok=True)
   subprocess.run(['node',str(ROOT/'tests/render_http_error_browser_smoke.mjs'),f'http://127.0.0.1:{server.server_port}',str(out)],check=True,timeout=140)
   assert not cross_scenarios, ("cross-scenario requests",cross_scenarios)
   for name in MODES:
    matched={key:count for key,count in requests.items() if key[0]==name};assert matched,name
    # No automatic retry for typed source/render failures; each page fixture is visited once.
    assert max(matched.values())==1,(name,matched)
   for z,attempts in [(15,2),(16,1)]:
    tiles=[n for (zoom,_,_),n in admission_requests.items() if zoom==z]
    assert tiles and max(tiles)==attempts,(z,tiles)
   for label,z in [('zoom-fallback',14),('zoom-exact',15)]:
    with Image.open(out/(label+'.png')) as png:
     pixels=png.convert('RGB').getcolors(png.width*png.height)
     count=sum(n for n,px in pixels if all(abs(a-b)<=1 for a,b in zip(px,colors[z])))
     assert count>20_000,(label,count)
   assert base.partial_count>0 and base.fresh_count>0,(base.partial_count,base.fresh_count)
   print('HTTP statuses per tile exactly once; real partial receipt & manual recovery',dict(collections.Counter({name:sum(v for k,v in requests.items() if k[0]==name) for name in MODES})))
  finally:server.shutdown();worker.join(timeout=3)
