"""Actual example HTTP map and data-source smoke (requires Pillow)."""
import io,json,math,sys,urllib.request,urllib.parse,zipfile
from PIL import Image
base=sys.argv[1].rstrip('/')
def request(url,data=None):
    req=urllib.request.Request(base+url,data=json.dumps(data).encode() if data is not None else None,headers={'Content-Type':'application/json'} if data is not None else {})
    with urllib.request.urlopen(req,timeout=120) as r:return r.read()
health=json.loads(request('/healthz'));assert 'OpenStreetMap' in health['attribution'] and 'Copernicus' in health['attribution']
layers={x['id']:x for x in json.loads(request('/layers'))}
assert layers['contours']['feature_count']==127 and layers['heights']['feature_count']==63
assert layers['coastline']['feature_count']==23 and layers['index-contours']['feature_count']==22
assert layers['paths']['min_zoom']==16 and layers['poi']['min_zoom']==17
assert layers['major-roads']['kind']=='postgis' and layers['secondary-roads']['kind']=='postgis'
assert layers['buildings']['kind']=='postgis' and layers['buildings']['source_id']=='monaco'
z=15;n=2**z;lon,lat=7.4245,43.7384
x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
for layer in ['relief','buildings']:
 raw=request(f'/tiles/{layer}/{z}/{x}/{y}.png?renderer=cpu')
 img=Image.open(io.BytesIO(raw)).convert('RGBA');assert img.size==(256,256) and img.getchannel('A').getbbox(),layer
 print(layer,'actual PNG',len(raw))
meta=json.loads(request('/api/catalog/monaco/areas'));assert meta['srid']==3857
cap=request('/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities');assert b'OpenStreetMap' in cap and b'Attribution' in cap
archive=request('/exports/xyz',{'zoom':z,'tile_range':{'x_min':x,'x_max':x,'y_min':y,'y_max':y},'layers':[{'id':'relief'},{'id':'buildings'}],'renderer':'cpu'})
with zipfile.ZipFile(io.BytesIO(archive)) as f:
 assert f.testzip() is None
 m=json.loads(f.read('manifest.json'));assert m['complete'] and m['written_tiles']==2 and m['attribution']==health['attribution']
print('Actual PBF/PostGIS + real DEM/contours/heights + attribution/ZIP PASS')
