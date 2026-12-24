#!/usr/bin/env python3
"""Two different road classes on one tile; grade-separated crossing and WMS/XYZ parity."""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.parse,urllib.request
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();half=20037508.342789244
with tempfile.TemporaryDirectory() as d:
 root=pathlib.Path(d)
 # Pixel-aligned crossing at (128,128) of tile z1/x1/y1.
 def at(x,y):
  lon=x/256*180;lat=math.degrees(math.atan(math.sinh(-y/256*math.pi)));return [lon,lat]
 def layer(id,a,b,color,level):
  (root/(id+'.geojson')).write_text(json.dumps({'type':'Feature','properties':{'tags':{'layer':str(level)}},'geometry':{'type':'LineString','coordinates':[at(*a),at(*b)]}}))
  return {'id':id,'title':id,'kind':'geojson','path':id+'.geojson','style':{'road_attributes':True,'width':4,'stroke':color,'casing':{'width':8,'color':[0,0,0,1]},'generalize':False}}
 layers=[layer('horizontal',(30,128),(220,128),[1,0,0,1],0),layer('vertical',(128,30),(128,220),[0,1,0,1],0),layer('bridge',(128,30),(128,220),[0,1,0,1],1)]
 (root/'config.json').write_text(json.dumps({'layers':layers,'renderer':'cpu'}))
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')};env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'))
 process=subprocess.Popen([str(binary)],env=env,cwd=root,stdout=subprocess.DEVNULL,stderr=None)
 try:
  def get(path):
   with urllib.request.urlopen(base+path,timeout=60) as r:return r.read()
  for _ in range(100):
   try:get('/healthz');break
   except OSError:time.sleep(.2)
  else:raise RuntimeError('server not ready')
  def img(path):return Image.open(io.BytesIO(get(path))).convert('RGBA')
  def composite(ids):return img('/composite/1/1/1.png?'+urllib.parse.urlencode({'layers':ids,'renderer':'cpu'}))
  grouped=composite('horizontal,vertical');bridge=composite('bridge,horizontal')
  # At x=131 the vertical road's casing would cover the horizontal red interior
  # if the network were painted as independent complete layers.
  assert grouped.getpixel((131,128))[0]>220,grouped.getpixel((131,128))
  assert bridge.getpixel((131,128))[0]<35,bridge.getpixel((131,128))
  q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=f'0,{-half},{half},0',WIDTH=256,HEIGHT=256,LAYERS='horizontal,vertical',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu'))
  assert img('/wms?'+q).tobytes()==grouped.tobytes(),'ordinary WMS does not match grouped XYZ'
  print('PASS: shared road casings, bridge ordering, ordinary WMS/XYZ parity')
 finally:process.terminate();process.wait(timeout=10)
