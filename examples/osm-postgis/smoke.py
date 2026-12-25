"""Actual example HTTP map and data-source smoke (requires Pillow)."""
import io,json,math,os,sys,urllib.request,urllib.parse,zipfile,uuid
from pathlib import Path
from PIL import Image
base=sys.argv[1].rstrip('/')
def request(url,data=None,method=None):
    req=urllib.request.Request(base+url,data=json.dumps(data).encode() if data is not None else None,headers={'Content-Type':'application/json'} if data is not None else {},method=method)
    with urllib.request.urlopen(req,timeout=120) as r:return r.read()
health=json.loads(request('/healthz'));assert 'OpenStreetMap' in health['attribution'] and 'Copernicus' in health['attribution']
layers={x['id']:x for x in json.loads(request('/layers'))}
assert layers['contours']['feature_count']==127 and layers['heights']['feature_count']==63
assert layers['coastline']['feature_count']==23 and layers['index-contours']['feature_count']==22
assert layers['paths']['min_zoom']==14 and layers['poi']['min_zoom']==14 and layers['poi']['style']['civil_symbols'] is True
path_categories=layers['paths']['style']['feature_zoom']['categories']
assert path_categories['track'][0]==14 and path_categories['footway'][0]==16
assert layers['major-roads']['kind']=='postgis' and layers['secondary-roads']['kind']=='postgis'
assert layers['buildings']['kind']=='postgis' and layers['buildings']['source_id']=='monaco'
# Compose provisions all four presets over the same read-only configured aliases.
projects={p['id']:p for p in json.loads(request('/api/projects'))['projects']}
for preset in ['russian-topo','osm-overview','usgs-civil','european-topo']:
 project='example-'+preset
 assert project in projects,project
 local=json.loads(request('/api/projects/'+project+'/layers'))
 expected=list(layers) if preset=='russian-topo' else [id for id in layers if id not in ('paper-background','hillshade-light','rural-settlement')]
 assert [l['id'] for l in local]==expected
 assert next(l for l in local if l['id']=='buildings')['source_id']=='monaco'
print('All four automatically provisioned editable styles share the Monaco catalogue')

# The Russian example alone switches the actual server-composed base at z10.
# Render the background independently of foreground water/buildings/roads,
# and explicitly request off-zoom layers to exercise the server visibility gate.
ru='/api/projects/example-russian-topo'
russian={l['id']:l for l in json.loads(request(ru+'/layers'))}
for id in ('relief','hillshade','natural-areas'):
 assert russian[id]['max_zoom']==9,id
for id in ('green','forest'):assert russian[id]['max_zoom']==22,id
assert russian['landuse']['max_zoom']==22 and russian['landuse']['style']['feature_zoom']['default_range']==[0,0]
assert russian['landuse']['style']['feature_zoom']['categories']['farmland']==[8,9]
for id in ('landuse','buildings'):
 assert russian[id]['style']['feature_fill']['field']=='tags.map:quarter_class'
assert russian['buildings']['style']['building_aggregation']['separate_feature_fill'] is True
assert layers['buildings']['style'].get('feature_fill') is None
for id in ('paper-background','hillshade-light'):
 assert russian[id]['min_zoom']==10 and russian[id]['max_zoom']==22 and russian[id]['visible']
assert abs(russian['hillshade']['opacity']-.67)<1e-6 and abs(russian['hillshade-light']['opacity']-.2)<1e-6
assert not layers['paper-background']['visible'] and not layers['hillshade-light']['visible']
terrain_ids=['paper-background','relief','hillshade','hillshade-light']
terrain_q=urllib.parse.urlencode(dict(layers=','.join(terrain_ids),renderer='cpu',priorities='0,1,2,3',buffer=4))
def coordinate(z,lon=7.4245,lat=43.7384):
 n=2**z
 return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
def layer_tile(id,z,x,y):
 return Image.open(io.BytesIO(request(f'{ru}/tiles/{id}/{z}/{x}/{y}.png?renderer=cpu'))).convert('RGBA')
def base_image(z,x,y):
 return Image.open(io.BytesIO(request(f'{ru}/composite/{z}/{x}/{y}.png?'+terrain_q))).convert('RGBA')
out=os.getenv('MAP_SOVIET_ZOOM_EVIDENCE')
if out: Path(out).mkdir(parents=True,exist_ok=True)
for zz in (8,9,10,12,16,22):
 xx,yy=coordinate(zz)
 img=base_image(zz,xx,yy)
 assert img.size==(256,256)
 if zz<=9:
  assert layer_tile('paper-background',zz,xx,yy).getchannel('A').getbbox() is None
  assert layer_tile('hillshade-light',zz,xx,yy).getchannel('A').getbbox() is None
  assert any(a and max(r,g,b)-min(r,g,b)>8 for r,g,b,a in img.getdata()),zz
 else:
  assert layer_tile('relief',zz,xx,yy).getchannel('A').getbbox() is None
  assert layer_tile('hillshade',zz,xx,yy).getchannel('A').getbbox() is None
  paper=layer_tile('paper-background',zz,xx,yy)
  assert paper.getextrema()==((255,255),)*4,(zz,paper.getextrema())
  assert all(a==255 and r==g==b and r>=215 for r,g,b,a in img.getdata()),zz
  if zz==16:
   assert img.getchannel('R').getextrema()[0]<255,'real DSM should cast a visible gentle shadow'
 if out:
  img.save(Path(out)/f'soviet-background-z{zz}.png')
  visible=[l['id'] for l in russian.values() if l['visible'] and l['min_zoom']<=zz<=l['max_zoom']]
  query=urllib.parse.urlencode(dict(layers=','.join(visible),renderer='cpu',priorities=','.join(str(i) for i in range(len(visible))),buffer=4))
  full=Image.open(io.BytesIO(request(f'{ru}/composite/{zz}/{xx}/{yy}.png?'+query))).convert('RGBA')
  full.save(Path(out)/f'soviet-map-z{zz}.png')
# The paper is a cartographic world polygon, not DEM data: it covers
# the extreme WebMercator edges even where the example has no geography.
n=2**22;_,cy=coordinate(22)
for xx,yy in ((0,0),(n-1,0),(0,n-1),(n-1,n-1),(0,cy),(n-1,cy)):
 assert layer_tile('paper-background',22,xx,yy).getextrema()==((255,255),)*4,(xx,yy)
xx,yy=coordinate(10);url=base+f'{ru}/composite/10/{xx}/{yy}.png?'+terrain_q
with urllib.request.urlopen(url,timeout=120) as a, urllib.request.urlopen(url,timeout=120) as b:
 assert b.headers.get('X-Map-Cache')=='HIT' and a.read()==b.read()
print('Russian preset: colored real DSM z8/9, opaque white + achromatic light relief z10/16/22, all Mercator edges and warm cache PASS')
# Actual Monaco geometry: every opaque building footprint is black, even
# if the underlying source class is unknown. Colors belong to quarters.
xx,yy=coordinate(18);actual=layer_tile('buildings',18,xx,yy)
assert actual.getchannel('A').getbbox()
assert sum(1 for r,g,b,a in actual.getdata() if a==255 and max(r,g,b)<=1)>0
assert all(max(r,g,b)<=1 for r,g,b,a in actual.getdata() if a==255)
assert all(tuple(c)==(0,0,0,1) for c in russian['buildings']['style']['feature_fill']['categories'].values())
assert russian['landuse']['style']['feature_fill']['categories']['unknown']==[1,1,1,1]
assert russian['rural-settlement']['style']['fill']==russian['landuse']['style']['feature_fill']['categories']['rural']
print('Actual Monaco detailed black footprints and quarter color separation PASS')
if out:actual.save(Path(out)/'actual-monaco-black-buildings-z18.png')


z=15;n=2**z;lon,lat=7.4245,43.7384
x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
for layer in ['relief','buildings']:
 raw=request(f'/tiles/{layer}/{z}/{x}/{y}.png?renderer=cpu')
 img=Image.open(io.BytesIO(raw)).convert('RGBA');assert img.size==(256,256) and img.getchannel('A').getbbox(),layer
 print(layer,'actual PNG',len(raw))
meta=json.loads(request('/api/catalog/monaco/areas'));assert meta['srid']==3857
# Contract consumed by the scoped project inspector: real active source binding
# and inherited group/leaf filters, plus read-only scoped table metadata.
slug='metadata-smoke-'+uuid.uuid4().hex[:8];prefix='/api/projects/'+slug
assert json.loads(request(prefix,{'title':'Metadata smoke','clone_configured':False}))['applied']
group_filter={'op':'ne','column':'kind','value':'water'};leaf_filter={'op':'eq','column':'kind','value':'building'}
draft={'title':'Metadata smoke','sources':[{'kind':'catalog','id':'area-source','source_id':'monaco','table_id':'areas'}],
       'nodes':[{'kind':'group','id':'group','title':'Group','filter':group_filter,'children':[{'kind':'layer','id':'buildings','title':'Buildings','source_id':'area-source','filter':leaf_filter,'visible':False,'style':layers['buildings']['style']}]}]}
assert json.loads(request(prefix,draft,'PUT'))['applied']
active=json.loads(request(prefix))['active'];assert active['nodes'][0]['filter']==group_filter and active['nodes'][0]['children'][0]['filter']==leaf_filter
binding=json.loads(request(prefix+'/layers'))[0];assert binding['source_id']=='monaco' and binding['table_id']=='areas'
scoped_meta=json.loads(request(prefix+'/catalog/monaco/areas'))
assert scoped_meta==meta and any(c['name']=='kind' for c in scoped_meta['columns'])
print('Actual Monaco scoped PostGIS metadata and inherited project filter contract PASS')
req=urllib.request.Request(base+prefix+'/layers/buildings/query-preview',data=json.dumps({'limit':7}).encode(),headers={'Content-Type':'application/json'})
with urllib.request.urlopen(req,timeout=30) as resp:
    assert resp.headers.get('Cache-Control')=='no-store'
    preview=json.load(resp)
assert preview['executed'] is False and len(preview['parameters'])==3 and ' AND ' in preview['sql']
extra='not-interpolated-private-literal'
preview=json.loads(request(prefix+'/layers/buildings/query-preview',{'limit':7,'filter':{'op':'ne','column':'kind','value':extra}}))
assert preview['executed'] is False and len(preview['parameters'])==4 and extra not in json.dumps(preview)
print('Actual Monaco scoped read-only query template preserves inherited filters PASS')


cap=request('/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities');assert b'OpenStreetMap' in cap and b'Attribution' in cap
archive=request('/exports/xyz',{'zoom':z,'tile_range':{'x_min':x,'x_max':x,'y_min':y,'y_max':y},'layers':[{'id':'relief'},{'id':'buildings'}],'renderer':'cpu'})
with zipfile.ZipFile(io.BytesIO(archive)) as f:
 assert f.testzip() is None
 m=json.loads(f.read('manifest.json'));assert m['complete'] and m['written_tiles']==2 and m['attribution']==health['attribution']
print('Actual PBF/PostGIS + real DEM/contours/heights + attribution/ZIP PASS')
# Actual PostGIS classified sign mode: z13 gated; z14 major classes visible,
# z18 detail symbols distinct from the original uniform marker renderer.
for zz in [13,14,18]:
 # Actual named OSM hospital node (n9958803696) anchors a detailed sign tile.
 sign_lon,sign_lat=7.4241895,43.7374973
 nn=2**zz;xx=int((sign_lon+180)/360*nn);yy=int((1-math.asinh(math.tan(math.radians(sign_lat)))/math.pi)/2*nn)
 rgba=Image.open(io.BytesIO(request(f'/tiles/poi/{zz}/{xx}/{yy}.png?renderer=cpu'))).convert('RGBA');assert bool(rgba.getchannel('A').getbbox())==(zz>=14)
 if zz>=14:
  old_style={**layers['poi']['style'],'civil_symbols':False}
  old=Image.open(io.BytesIO(request(f'/tiles/poi/{zz}/{xx}/{yy}.png?'+urllib.parse.urlencode(dict(renderer='cpu',style=json.dumps(old_style)))))).convert('RGBA');assert rgba.tobytes()!=old.tobytes()
print('Actual Monaco civil POI class signs at z14/z18 and z13 gate PASS')
# Real PostGIS-backed full style. Keep two adjacent source tiles aligned so
# WMS/ZIP exercise the same deterministic world-pixel arrangement as XYZ.
assert health['style_features']['max_shared_layers']==32
ids=[l['id'] for l in layers.values() if l['visible'] and l['opacity']>0]
assert len(ids)==26,ids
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
print('Actual 26-layer PostGIS/DEM shared composition XYZ/WMS/ZIP RGBA parity PASS')
# Repeated identical tile should return byte-identical PNG via the server cache.
warm_url=base+f'/composite/{z}/{x}/{y}.png?'+q
with urllib.request.urlopen(warm_url,timeout=120) as first:
    cold_or_warm=first.read()
with urllib.request.urlopen(warm_url,timeout=120) as second:
    assert second.headers.get('X-Map-Cache')=='HIT'
    assert second.read()==cold_or_warm
print('Actual PostGIS shared composite warm cache PASS')

# All 26 existing dynamic/raster/DEM sources follow the same POST route without overrides; exact byte/RGBA parity.
assert health['style_features']['composite_preview'] and health['style_features']['max_composite_layers']==128
post_url=f'/composite/{z}/{x}/{y}.png'
body={'layers':[{'id':i} for i in ids],'renderer':'cpu','buffer':4,'priorities':priorities}
post_png=request(post_url,body)
assert Image.open(io.BytesIO(post_png)).convert('RGBA').tobytes()==tiles[0].tobytes()
# Real PostGIS vector override plus relief opacity in one response; no change to saved cache.
body['layers'][ids.index('buildings')]['style']={**layers['buildings']['style'],'fill':[1,0,1,1]}
body['layers'][ids.index('relief')]['opacity']=.25
preview=request(post_url,body)
assert Image.open(io.BytesIO(preview)).convert('RGBA').tobytes()!=tiles[0].tobytes()
assert request(post_url+'?'+q)==cold_or_warm
print('Actual 26-layer POST preview: vector/raster draft, saved parity and cache isolation PASS')
