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
# Real PostGIS-backed full style. Keep two adjacent source tiles aligned so
# WMS/ZIP exercise the same deterministic world-pixel arrangement as XYZ.
assert health['style_features']['max_shared_layers']==32
ids=[l['id'] for l in layers.values() if l['visible'] and l['opacity']>0]
assert len(ids)==19,ids
z=18;n=2**z;x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
o=20037508.342789244;span=2*o/n
bbox=[-o+x*span,o-(y+1)*span,-o+(x+2)*span,o-y*span]
priorities=list(range(len(ids)))
q=urllib.parse.urlencode(dict(layers=','.join(ids),priorities=','.join(map(str,priorities)),buffer=4,renderer='cpu'))
tiles=[Image.open(io.BytesIO(request(f'/composite/{z}/{i}/{y}.png?'+q))).convert('RGBA') for i in [x,x+1]]
assert all(t.size==(256,256) and t.getchannel('A').getbbox() for t in tiles)
stitched=Image.new('RGBA',(512,256));stitched.paste(tiles[0],(0,0));stitched.paste(tiles[1],(256,0))
wms=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,bbox)),WIDTH=512,HEIGHT=256,LAYERS=','.join(ids),STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,PRIORITIES=','.join(map(str,priorities)),renderer='cpu'))
assembled=Image.open(io.BytesIO(request('/wms?'+wms))).convert('RGBA')
assert assembled.size==stitched.size and assembled.tobytes()==stitched.tobytes()
archive=request('/exports/xyz',{'zoom':z,'tile_range':{'x_min':x,'x_max':x+1,'y_min':y,'y_max':y},'layers':[{'id':i} for i in ids],'renderer':'cpu','shared_declutter':{'buffer':4,'priorities':priorities}})
with zipfile.ZipFile(io.BytesIO(archive)) as f:
    assert f.testzip() is None
    m=json.loads(f.read('manifest.json'));assert m['complete'] and m['written_tiles']==2 and m['attribution']==health['attribution']
    for i,t in enumerate(tiles): assert Image.open(io.BytesIO(f.read(f'composite/{z}/{x+i}/{y}.png'))).convert('RGBA').tobytes()==t.tobytes()
print('Actual 19-layer PostGIS/DEM shared composition XYZ/WMS/ZIP RGBA parity PASS')
