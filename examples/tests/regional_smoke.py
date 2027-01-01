"""Actual regional renderer through Compose HTTP entry point."""
import io,json,math,sys,urllib.parse,urllib.request,urllib.error
from pathlib import Path
from PIL import Image
base=sys.argv[1]
from tegola_regional_gate import RegionalGate
gate=RegionalGate(base);scoped=gate.clone_configured()
def get(path):
    if path.startswith(("/composite/","/tiles/","/wms?")):path=scoped+path
    gate.before_render(path)
    with urllib.request.urlopen(base+path,timeout=120) as res:return res.read()
health=json.loads(get('/healthz'))
assert health['backend']=='cpu'
assert 'OpenStreetMap' in health['attribution']
assert 'Copernicus' in health['attribution']
layers={entry['id']:entry for entry in json.loads(get('/layers'))}
assert {'relief','hillshade','hillshade-light','contours','index-contours','heights','buildings'}<=layers.keys()
assert layers['buildings']['source_id']=='regional'
for id,physical in (('contours','contours'),('index-contours','index_contours')):
    assert layers[id]['source_id']=='regional-terrain'
    meta=json.loads(get('/api/catalog/regional-terrain/'+id))
    assert meta['srid']==3857 and meta['table']==physical and meta['geometry_column']=='way'

for table,physical in (('areas','planet_osm_polygon'),('lines','planet_osm_line'),('points','planet_osm_point')):
    meta=json.loads(get('/api/catalog/regional/'+table))
    assert meta['srid']==3857 and meta['table']==physical and meta['geometry_column']=='way'
assert 'mid-buildings' not in layers
def png(raw):
    im=Image.open(io.BytesIO(raw)).convert('RGBA');assert im.size==(256,256);return im
# The actual Tula extract's generated direct-table settings must also serve
# overview zooms from the existing active generation, including adjacent tiles.
for low_z in (4,7):
    n_low=2**low_z
    tx=int((37.62+180)/360*n_low);ty=int((1-math.asinh(math.tan(math.radians(54.19)))/math.pi)/2*n_low)
    ids=[id for id,v in layers.items() if v['visible'] and v['min_zoom']<=low_z<=v['max_zoom']]
    low_q=urllib.parse.urlencode(dict(layers=','.join(ids),renderer='cpu',priorities=','.join(map(str,range(len(ids)))),buffer=4))
    span_low=2*20037508.342789244/n_low
    for low_x in (tx,tx+1):
        actual=png(get(f'/composite/{low_z}/{low_x}/{ty}.png?'+low_q))
        low_bbox=[-20037508.342789244+low_x*span_low,20037508.342789244-(ty+1)*span_low,-20037508.342789244+(low_x+1)*span_low,20037508.342789244-ty*span_low]
        low_wms=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,low_bbox)),WIDTH=256,HEIGHT=256,LAYERS=','.join(ids),STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,PRIORITIES=','.join(map(str,range(len(ids)))),renderer='cpu'))
        assert actual.tobytes()==png(get('/wms?'+low_wms)).tobytes(),(low_z,low_x)
print('Actual small Tula extract adjacent z4/z7 composite and WMS exact parity; generation unchanged')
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
# All nine selectable style palettes must instantiate on the actual regional catalogue
# without changing its configured source aliases or detail partitions.
import uuid
listing=json.loads(get('/api/projects'))
assert {p['id'] for p in listing['presets']}=={'russian-topo','osm-overview','usgs-civil','european-topo','city-light','city-night','soviet-civil','swiss-topo','us-topo'}
for preset in listing['presets']:
    key='regional-style-'+uuid.uuid4().hex[:8]
    req=urllib.request.Request(base+'/api/projects/'+key,data=json.dumps({'title':preset['title'],'preset':preset['id']}).encode(),headers={'Content-Type':'application/json'},method='POST')
    try:
        with urllib.request.urlopen(req,timeout=120) as r:assert json.load(r)['applied']
    except urllib.error.HTTPError as e:
        raise AssertionError((preset['id'],e.code,e.read()[:512])) from e
    active=json.loads(get('/api/projects/'+key))['active']
    assert {v['layer_id'] for v in active['sources']}==set(layers)
    assert len(json.loads(get('/api/projects/'+key+'/builtin-symbols'))['symbols'])==84
    scoped={v['id']:v for v in json.loads(get('/api/projects/'+key+'/layers'))}
    assert scoped['overview-major-roads']['max_zoom']==layers['overview-major-roads']['max_zoom']
    assert scoped['buildings']['min_zoom']==layers['buildings']['min_zoom']
    assert png(get('/api/projects/'+key+f'/tiles/major-roads/{z}/{x}/{y}.png?renderer=cpu')).size==(256,256)
print('Nine templates use actual configured regional source aliases, symbol library and original scale gates')

gate.verify_no_direct()
