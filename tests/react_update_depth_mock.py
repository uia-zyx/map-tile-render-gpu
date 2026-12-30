"""Production UI regression: local deterministic geodata metadata/partial PNG/HTTP500 service. No real data."""
import http.server,json,io,re,threading,pathlib,urllib.parse,time,subprocess,sys
from PIL import Image
ROOT=pathlib.Path(__file__).resolve().parents[1];DIST=ROOT/'web/dist'
config=json.loads((ROOT/'examples/import/config.json').read_text()); raw=config['layers']; style_layers=[]
for i,l in enumerate(raw):
 c=dict(l);c['visible']=True;c['opacity']=1;c['min_zoom']=c.get('min_zoom',0);c['max_zoom']=c.get('max_zoom',22);c['blend_mode']='normal';c['queryable']=True;c['attributes_queryable']=True;c['local_additions_eligible']=True
 geom='LineString' if any(k in c['id'] for k in ('road','path','rail','stream','line','contour','coast','barrier')) else 'Point' if any(k in c['id'] for k in ('place','poi','height','tree','point')) else 'Polygon'
 if c['kind'] not in ('raster','hillshade'):
  c['geometry_type']=geom;c['source_id']='regional';c['table_id']='lines' if geom=='LineString' else 'points' if geom=='Point' else 'areas';c['feature_count']=100;c['field_hints']=[{'name':'name','types':['string']}]
  if c['id']=='minor-roads':c['geometry_type']='Geometry';c['feature_count']=0
 style_layers.append(c)
view={'lon':37.617,'lat':54.193,'zoom':14};project={'title':'React regression fixture','view':view,'sources':[{'kind':'configured','id':l['id'],'layer_id':l['id']} for l in style_layers]+[{'kind':'drawing','id':'draw-1234567890abcdef','host_layer_id':'minor-roads','geometry':'line','revision':1}],'nodes':[{'kind':'layer','id':l['id'],'title':l['title'],'source_id':l['id'],'style':l.get('style',{}),'visible':True,'opacity':1,'min_zoom':l['min_zoom'],'max_zoom':l['max_zoom']} for l in style_layers]};rev='a'*32
features={k:True for k in ('linked_styles','project_palettes','style_expressions','raster_display','symbol_passes','polygon_fills','labels','dash','casing','symbol','hatch','pattern','point_asset','point_outline','feature_fill','spatial_mask','civil_symbols','shared_overlap','composite_batch','composite_preview','partial_composite','layer_blend','vector_mvt','road_network','line_options')};features.update(max_composite_layers=128,max_shared_layers=32)
health={'status':'ok','backend':'cpu','gpu_available':False,'view':view,'style_features':features,'label_fonts':[]}; receipts={}; lock=threading.Lock(); cnt=0; partial_count=0; error_count=0; fresh_count=0; png=io.BytesIO();Image.new('RGBA',(256,256),(245,235,214,255)).save(png,format='PNG');png=png.getvalue()
class H(http.server.SimpleHTTPRequestHandler):
 def __init__(self,*args,**kw):super().__init__(*args,directory=str(DIST),**kw)
 def log_message(self,*a):pass
 def send_json(self,obj,status=200):
  b=json.dumps(obj,ensure_ascii=False).encode();self.send_response(status);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(b)));self.end_headers();self.wfile.write(b)
 def route(self,body=None):
  global cnt,partial_count,error_count,fresh_count
  p=urllib.parse.urlparse(self.path).path; q=p.removeprefix('/api/projects/react-fixture')
  if p=='/api/projects':return self.send_json({'enabled':True,'projects':[{'id':'react-fixture','title':project['title']}],'presets':[]})
  if p=='/api/projects/react-fixture':return self.send_json({'id':'react-fixture','active':project,'applied':True,'revision':rev})
  if q=='/healthz':return self.send_json(health)
  if q=='/layers':return self.send_json(style_layers)
  if q.startswith('/catalog/'):return self.send_json({'geometry_type':'LineString','columns':[{'name':'name','type':'text','filterable':True}],'schema':'fixture','table':'lines'})
  if q=='/available-sources':return self.send_json({'configured':style_layers,'catalog':{'sources':[],'trees':[]},'manual_sql':False})
  if q=='/assets':return self.send_json({'assets':[]})
  if q=='/builtin-symbols':return self.send_json({'symbols':[]})
  if q.startswith('/diagnostics/'):
   time.sleep(.12) # permit overlapping old/new generation receipt callbacks
   return self.send_json(receipts.get(q.split('/')[-1],{}))
  match=re.search(r'/composite/(\d+)/(\d+)/(\d+)\.png',q)
  if match:
   z,x,y=map(int,match.groups());ls=[l['id'] for l in (body or {}).get('layers',[])];ls=ls or ['minor-roads'];partial=not (body or {}).get('fresh',False)
   with lock:
    cnt+=1;ordinal=cnt
    if not partial:fresh_count+=1
    elif ordinal%7==0:error_count+=1
    else:partial_count+=1
   if partial and ordinal%7==0:return self.send_json({'error':'fixture render timeout'},500)
   self.send_response(200);self.send_header('Content-Type','image/png');self.send_header('Content-Length',str(len(png)))
   if partial:
    with lock:
     receipt=f'{ordinal:032x}'; receipts[receipt]={'tile':{'z':z,'x':x,'y':y},'requested':len(ls),'rendered':len(ls)-1,'all_failed':len(ls)==1,'issues':[{'layer_id':'minor-roads' if 'minor-roads' in ls else ls[-1],'source_alias':'regional','code':'query_timeout','mask_source_id':None}]}
    self.send_header('X-Map-Partial','true');self.send_header('X-Map-Diagnostic',receipt)
   self.end_headers();self.wfile.write(png);return
  if q.startswith('/tiles/'):
   self.send_response(200);self.send_header('Content-Type','image/png');self.send_header('Content-Length',str(len(png)));self.end_headers();self.wfile.write(png);return
  if p=='/studio' or p=='/':self.path='/index.html';return super().do_GET()
  if p.startswith('/assets/'):return super().do_GET()
  return self.send_json({},404)
 def do_GET(self):
  try:self.route()
  except (BrokenPipeError,ConnectionResetError):pass
 def do_POST(self):
  try:self.route(json.loads(self.rfile.read(int(self.headers.get('Content-Length','0'))) or b'{}'))
  except (BrokenPipeError,ConnectionResetError):pass
if __name__=='__main__':
 with http.server.ThreadingHTTPServer(('127.0.0.1',0),H) as server:
  worker=threading.Thread(target=server.serve_forever,daemon=True);worker.start()
  try:
   base=f'http://127.0.0.1:{server.server_port}'
   out=pathlib.Path(sys.argv[1]).resolve();out.mkdir(parents=True,exist_ok=True)
   subprocess.run(['node',str(ROOT/'tests/react_update_depth_browser_smoke.mjs'),base,str(out)],check=True,timeout=140)
   assert partial_count>0 and error_count>0 and fresh_count>0,(partial_count,error_count,fresh_count)
   print('UI stress: partial',partial_count,'HTTP500',error_count,'fresh retry',fresh_count)
  finally:
   print('UI stress totals: requests',cnt,'partial',partial_count,'HTTP500',error_count,'fresh',fresh_count,flush=True)
   server.shutdown();worker.join(timeout=3)
