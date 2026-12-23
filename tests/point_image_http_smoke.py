"""Optional actual HTTP smoke after the integrated binary build. No network except loopback."""
import io,json,math,os,socket,subprocess,tempfile,time,urllib.request,urllib.parse,urllib.error,zipfile
from pathlib import Path
from contextlib import contextmanager
from PIL import Image
ROOT=Path(__file__).resolve().parents[1]
BIN=Path(os.environ.get('POINT_IMAGE_BINARY',ROOT/'target/debug/map-tile-render-gpu')).resolve()
SVG=b'<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32" viewBox="0 0 64 32"><path d="M4 28 L32 3 L60 28 Z" fill="#247155" stroke="#153a38" stroke-width="2"/></svg>'
def get(url):
 with urllib.request.urlopen(url,timeout=60) as r:return r.read()
def post(url,body,kind):
 with urllib.request.urlopen(urllib.request.Request(url,data=body,headers={'content-type':kind}),timeout=60) as r:return r.read()
def png(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
@contextmanager
def server(conf,store):
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') and 'OPENAI' not in k}
 env.update(MAP_CONFIG=str(conf),MAP_PATTERNS_DIR=str(store),MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='auto',MAP_GPU_BACKEND='vulkan')
 p=subprocess.Popen([str(BIN)],cwd=ROOT,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
 try:
  for _ in range(120):
   if p.poll() is not None:raise RuntimeError('server exited')
   try: health=json.loads(get(base+'/healthz'));break
   except OSError:time.sleep(.25)
  else:raise RuntimeError('server startup timeout')
  assert health['style_features']['point_asset'];yield base,health
 finally:p.terminate();p.wait(timeout=20)
with tempfile.TemporaryDirectory() as work:
 t=Path(work);store=t/'assets';store.mkdir();conf=t/'config.json'
 # Point x=0 on the z1 vertical tile seam, slightly south of equator.
 (t/'points.geojson').write_text(json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','properties':{'name':'Observation'},'geometry':{'type':'Point','coordinates':[0,-12]}}]}))
 style={'fill':[0,0,0,0],'stroke':[0,0,0,0],'width':0,'point':[1,0,0,1],'radius':1,'generalize':False}
 config={'renderer':'auto','view':{'lon':0,'lat':-12,'zoom':1},'layers':[{'id':'points','title':'Civil landmarks','kind':'geojson','path':'points.geojson','style':style}]};conf.write_text(json.dumps(config))
 with server(conf,store) as (base,_):
  asset=json.loads(post(base+'/patterns',SVG,'image/svg+xml'));assert png(get(base+'/patterns/'+asset['asset_id'])).getbbox()
 style['point_asset']={'asset_id':asset['asset_id'],'unit':'px','size':64,'dpi':96,'angle':30,'anchor':'center','opacity':.8}
 conf.write_text(json.dumps(config));O=20037508.342789244
 with server(conf,store) as (base,health):
  paths=[f'/tiles/points/1/{x}/1.png?renderer=cpu' for x in [0,1]];raw=[get(base+v) for v in paths];imgs=list(map(png,raw));assert all(i.getbbox() for i in imgs)
  wide=Image.new('RGBA',(512,256));wide.paste(imgs[0],(0,0));wide.paste(imgs[1],(256,0));assert not any(p[0]>200 and p[1]<10 and p[3]>0 for p in wide.getdata()),'primitive red point was not removed'
  q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',LAYERS='points',STYLES='',SRS='EPSG:3857',BBOX=f'{-O},{-O},{O},0',WIDTH=512,HEIGHT=256,FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu'))
  wms=png(get(base+'/wms?'+q));assert all(a==b or (a[3]==0 and b[3]==0) for a,b in zip(wms.getdata(),wide.getdata()))
  body={'zoom':1,'tile_range':{'x_min':0,'x_max':1,'y_min':1,'y_max':1},'layers':[{'id':'points','style':style}],'renderer':'cpu'}
  with zipfile.ZipFile(io.BytesIO(post(base+'/exports/xyz',json.dumps(body).encode(),'application/json'))) as z:assert {z.read(n) for n in z.namelist() if n.endswith('.png')}==set(raw)
  missing={**style,'point_asset':{**style['point_asset'],'asset_id':'0'*64}}
  try:get(base+paths[0]+'&'+urllib.parse.urlencode({'style':json.dumps(missing)}));raise AssertionError('missing symbol accepted')
  except urllib.error.HTTPError as e:assert e.code==400
  if health['gpu_available']:
   assert all(png(get(base+v.replace('renderer=cpu','renderer=gpu'))).tobytes()==i.tobytes() for v,i in zip(paths,imgs))
  print('point image actual SVG import, adjacent visible tiles, WMS+ZIP parity, missing asset explicit; GPU available:',health['gpu_available'])
