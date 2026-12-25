"""Actual regional renderer through Compose HTTP entry point."""
import io,json,math,sys,urllib.parse,urllib.request
from pathlib import Path
from PIL import Image
base=sys.argv[1]
def get(path):
    with urllib.request.urlopen(base+path,timeout=120) as res:return res.read()
health=json.loads(get('/healthz'))
assert health['backend']=='cpu'
assert 'OpenStreetMap' in health['attribution']
assert 'Copernicus' in health['attribution']
layers={entry['id']:entry for entry in json.loads(get('/layers'))}
assert {'relief','hillshade','hillshade-light','contours','index-contours','heights','buildings'}<=layers.keys()
assert layers['buildings']['source_id']=='regional'
for table,physical in (('areas','planet_osm_polygon'),('lines','planet_osm_line'),('points','planet_osm_point')):
    meta=json.loads(get('/api/catalog/regional/'+table))
    assert meta['srid']==3857 and meta['table']==physical and meta['geometry_column']=='way'
assert 'mid-buildings' not in layers
def png(raw):
    im=Image.open(io.BytesIO(raw)).convert('RGBA');assert im.size==(256,256);return im
z=15;n=2**z
x=int((37.62+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(54.19)))/math.pi)/2*n)
visible=[id for id,v in layers.items() if v['visible'] and v['min_zoom']<=z<=v['max_zoom']]
q=urllib.parse.urlencode(dict(layers=','.join(visible),renderer='cpu',priorities=','.join(map(str,range(len(visible)))),buffer=4))
full=png(get(f'/composite/{z}/{x}/{y}.png?'+q))
assert full.getchannel('A').getbbox() and full.getchannel('R').getextrema()[0]<240
origin=20037508.342789244;span=2*origin/n
bbox=[-origin+x*span,origin-(y+1)*span,-origin+(x+1)*span,origin-y*span]
wms=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS=','.join(visible),STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,PRIORITIES=','.join(map(str,range(len(visible)))),renderer='cpu'))
assert full.tobytes()==png(get('/wms?'+wms)).tobytes()
for id in ('buildings','hillshade-light','contours'):
    im=png(get(f'/tiles/{id}/{z}/{x}/{y}.png?renderer=cpu'))
    assert im.getchannel('A').getbbox(),id
out=Path(sys.argv[2]);out.parent.mkdir(parents=True,exist_ok=True);full.save(out)
print('Real regional DEM/vector CPU composite and WMS exact RGBA parity')
# All four style palettes must instantiate on the actual regional catalogue
# without changing its configured source aliases or detail partitions.
import uuid
listing=json.loads(get('/api/projects'))
assert {p['id'] for p in listing['presets']}=={'russian-topo','osm-overview','usgs-civil','european-topo'}
for preset in listing['presets']:
    key='regional-style-'+uuid.uuid4().hex[:8]
    req=urllib.request.Request(base+'/api/projects/'+key,data=json.dumps({'title':preset['title'],'preset':preset['id']}).encode(),headers={'Content-Type':'application/json'},method='POST')
    with urllib.request.urlopen(req,timeout=120) as r:assert json.load(r)['applied']
    active=json.loads(get('/api/projects/'+key))['active']
    assert {v['layer_id'] for v in active['sources']}==set(layers)
    assert len(json.loads(get('/api/projects/'+key+'/builtin-symbols'))['symbols'])==84
    scoped={v['id']:v for v in json.loads(get('/api/projects/'+key+'/layers'))}
    assert scoped['overview-major-roads']['max_zoom']==layers['overview-major-roads']['max_zoom']
    assert scoped['buildings']['min_zoom']==layers['buildings']['min_zoom']
    assert png(get('/api/projects/'+key+f'/tiles/major-roads/{z}/{x}/{y}.png?renderer=cpu')).size==(256,256)
print('Four templates use actual configured regional source aliases, symbol library and original scale gates')
