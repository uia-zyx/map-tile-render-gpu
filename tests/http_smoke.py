import io,json,math,sys,urllib.request,urllib.error,urllib.parse
from PIL import Image
base=sys.argv[1].rstrip('/')
def request(path):
 return urllib.request.urlopen(base+path,timeout=60).read()
def png(path):
 return Image.open(io.BytesIO(request(path))).convert('RGBA')
def xyz(lon,lat,z):
 n=2**z
 return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
health=json.loads(request('/healthz')); print('health',health)
assert health['status']=='ok'
layers=json.loads(request('/layers')); assert len(layers)>=6
x,y=xyz(37.6,55.75,14)
tile=f'/tiles/buildings/14/{x}/{y}.png'
image=png(tile+'?renderer=cpu')
assert image.size==(256,256) and image.getchannel('A').getbbox() is not None
style=urllib.parse.quote(json.dumps({'fill':[1,0,0,1],'stroke':[1,0,0,1],'width':1,'radius':3}))
red=png(tile+'?renderer=cpu&style='+style)
assert red.tobytes()!=image.tobytes()
if health['gpu_available']:
 gpu=png(tile+'?renderer=gpu'); assert gpu.getchannel('A').getbbox()
cap=request('/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetCapabilities');assert b'GetMap' in cap
R=20037508.342789244
cx=37.6/180*R;cy=R*math.asinh(math.tan(math.radians(55.75)))/math.pi
q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=f'{cx-1600},{cy-1600},{cx+1600},{cy+1600}',WIDTH=384,HEIGHT=384,LAYERS='forest,water,roads,buildings',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu'))
wm=png('/wms?'+q);assert wm.size==(384,384) and wm.getchannel('A').getbbox()
params=dict(urllib.parse.parse_qsl(q,keep_blank_values=True))
params['VERSION']='1.3.0';params['CRS']=params.pop('SRS')
wm13=png('/wms?'+urllib.parse.urlencode(params));assert wm13.tobytes()==wm.tobytes()
if health['gpu_available']:
 params['renderer']='gpu';gpu_wms=png('/wms?'+urllib.parse.urlencode(params));assert gpu_wms.size==wm.size and gpu_wms.getchannel('A').getbbox()
params['CRS']='EPSG:4326'
try:request('/wms?'+urllib.parse.urlencode(params));raise AssertionError('unsupported CRS accepted')
except urllib.error.HTTPError as e:assert e.code==400 and b'ServiceException' in e.read()
try:request('/tiles/buildings/23/0/0.png');raise AssertionError('invalid zoom accepted')
except urllib.error.HTTPError as e:assert e.code==400
home=request('/')
if b'id="root"' in home:
 import re
 assets=re.findall(rb'(?:src|href)="(/assets/[^"]+)"',home)
 assert assets
 for asset in assets:
  req=urllib.request.Request(base+asset.decode())
  with urllib.request.urlopen(req,timeout=30) as response:
   assert response.status==200 and response.read(),asset
   assert response.headers.get('Content-Type','').startswith(('text/javascript','text/css')),asset
else:
 assert b'<canvas' in home
try:request('/assets/nonexistent.js');raise AssertionError('missing asset accepted')
except urllib.error.HTTPError as e:assert e.code==404
print('HTTP smoke PASS')
