"""Actual renderer, real read-only PostGIS and GeoJSON, scoped WMS/attributes."""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
from osgeo import osr
binary=pathlib.Path(sys.argv[1]).resolve();out=pathlib.Path(sys.argv[2]).resolve();repo=pathlib.Path(__file__).resolve().parents[1]
assert os.environ.get('MAP_TILE_TEST_POSTGIS_DSN')
def call(base,path,method='GET',body=None):
 req=urllib.request.Request(base+path,method=method,data=json.dumps(body).encode() if body is not None else None,headers={'Content-Type':'application/json'})
 try:
  with urllib.request.urlopen(req,timeout=30) as r:return r.status,r.headers,r.read()
 except urllib.error.HTTPError as e:return e.code,e.headers,e.read()
def ok(base,path,method='GET',body=None):
 status,headers,data=call(base,path,method,body);assert status==200,(path,status,data[:500]);return headers,data
def merc(lon,lat):return (lon*20037508.342789244/180,math.log(math.tan(math.pi/4+math.radians(lat)/2))*6378137)
def info(prefix,layer,lon=37.6,lat=55.7,version='1.3.0',crs=3857,**extra):
 # A real exact center of pixel (64,64), top-left origin, non-square box.
 if crs==3857:x,y=merc(lon,lat)
 else:
  a=osr.SpatialReference();a.ImportFromEPSG(4326);a.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
  b=osr.SpatialReference();b.ImportFromEPSG(crs);b.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
  x,y,_=osr.CoordinateTransformation(a,b).TransformPoint(lon,lat)
 bb=[x-64.5*8,y-64.5*8,x+64.5*8,y+64.5*8]
 if crs in range(28404,28433) and version=='1.3.0':bb=[bb[1],bb[0],bb[3],bb[2]]
 q=dict(SERVICE='WMS',VERSION=version,REQUEST='GetFeatureInfo',BBOX=','.join(map(str,bb)),WIDTH=129,HEIGHT=129,LAYERS=layer,QUERY_LAYERS=layer,FORMAT='image/png',INFO_FORMAT='application/geo+json',STYLES='',FEATURE_COUNT=20,INFO_TOLERANCE=0)
 q.update({'SRS' if version=='1.1.1' else 'CRS':f'EPSG:{crs}','X' if version=='1.1.1' else 'I':64,'Y' if version=='1.1.1' else 'J':64});q.update(extra)
 return prefix+'/wms?'+urllib.parse.urlencode(q)
with tempfile.TemporaryDirectory() as work:
 root=pathlib.Path(work)
 geo={'type':'FeatureCollection','features':[{'type':'Feature','properties':{'name':'Map park','category':'show','secret':'NEVER_SEND_SECRET','nest':{'token':'NEVER_SEND_SECRET'}},'geometry':{'type':'Polygon','coordinates':[[[37.59,55.69],[37.61,55.69],[37.61,55.71],[37.59,55.71],[37.59,55.69]],[[37.603,55.702],[37.607,55.702],[37.607,55.707],[37.603,55.707],[37.603,55.702]]]}},{'type':'Feature','properties':{'name':'Hidden park','category':'hide'},'geometry':{'type':'Polygon','coordinates':[[[37.59,55.69],[37.61,55.69],[37.61,55.71],[37.59,55.71],[37.59,55.69]]]}}]}
 (root/'data.geojson').write_text(json.dumps(geo))
 cfg={'renderer':'cpu','view':{'lon':37.6,'lat':55.7,'zoom':14},'layers':[{'id':'park','title':'Park','kind':'geojson','path':'data.geojson','style':{'fill':[0,0.6,0.2,1],'width':0,'generalize':False,'feature_zoom':{'field':'category','default_range':[0,22],'categories':{'hide':[0,0]}}}},{'id':'places','title':'Places','kind':'postgis','style':{'point':[0,0,1,1],'radius':8,'generalize':False}}],'catalog':{'sources':[{'id':'db','title':'Real fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':'points','schema':'map_tile_test','table':'inspect_places','geometry_column':'geom'}]}],'trees':[{'source_id':'db','table_id':'points','nodes':[{'kind':'group','id':'onlyshown','title':'Show','filter':{'op':'eq','column':'category','value':'show'},'children':[{'kind':'layer','layer_id':'places'}]}]}]}}
 (root/'config.json').write_text(json.dumps(cfg))
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 env=dict(os.environ,MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_PATTERNS_DIR=str(root/'patterns'),MAP_WEB_DIST=str(repo/'web/dist'),MAP_FEATURE_INFO_COLUMNS='name,category',MAP_AI_ENABLE='0')
 log=root/'log';base=f'http://127.0.0.1:{port}'
 with log.open('wb') as stream:
  proc=subprocess.Popen([str(binary)],cwd=repo,env=env,stdout=stream,stderr=subprocess.STDOUT)
  try:
   for _ in range(150):
    try:
     if call(base,'/healthz')[0]==200:break
    except OSError:pass
    if proc.poll() is not None:raise AssertionError('renderer exited')
    time.sleep(.15)
   else:raise AssertionError('renderer readiness')
   for slug in ['inspector-ui','inspector-other']:ok(base,'/api/projects/'+slug,'POST',{'title':slug})
   p='/api/projects/inspector-ui';other='/api/projects/inspector-other'
   # Catalog's inherited filter must not be bypassed by project cloning.
   def names(path):
    headers,raw=ok(base,path);assert headers.get('Cache-Control')=='no-store';assert b'NEVER_SEND_SECRET' not in raw and b'Filtered private' not in raw;return [f['properties'].get('name') for f in json.loads(raw)['features']]
   assert names(info(p,'places'))==['Visible café']
   assert names(info(p,'places',version='1.1.1'))==['Visible café']
   assert names(info(p,'places',crs=32637))==['Visible café']
   assert names(info(p,'places',crs=28407,version='1.3.0'))==['Visible café']
   assert names(info(p,'places',crs=28407,version='1.1.1'))==['Visible café']
   assert names(info(p,'park'))==['Map park']
   assert names(info(p,'park',lon=37.605,lat=55.704))==[]
   # Actual GetMap and clicked point from same request and native plan.
   q=urllib.parse.urlsplit(info(p,'places'));params=dict(urllib.parse.parse_qsl(q.query));params['REQUEST']='GetMap';params['TRANSPARENT']='TRUE';params['STYLES']='';_,raw=ok(base,q.path+'?'+urllib.parse.urlencode(params));assert Image.open(io.BytesIO(raw)).convert('RGBA').getpixel((64,64))[2]>200
   assert call(base,info(p,'places',I=129))[0]==400
   assert call(base,info(p,'places',X=64))[0]==400
   assert call(base,info(p,'places',QUERY_LAYERS='park'))[0]==400
   assert call(base,info(p,'places',FEATURE_COUNT=51))[0]==400
   assert b'GetFeatureInfo' in ok(base,p+'/wms?REQUEST=GetCapabilities')[1]
   a=json.loads(ok(base,p+'/layers/places/attributes?offset=0&limit=20')[1]);b=json.loads(ok(base,p+'/layers/places/attributes?offset=20&limit=20')[1]);assert len(a['features'])==20 and a['has_more'] and len(b['features'])==4 and not b['has_more'];assert len({f['properties']['name'] for f in a['features']+b['features']})==24
   assert 'NEVER_SEND_SECRET' not in json.dumps(a)+json.dumps(b) and 'Filtered private' not in json.dumps(a)+json.dumps(b)
   assert call(base,p+'/layers/places/attributes?offset=10001')[0]==400
   assert call(base,'/api/projects/missing/layers/places/attributes')[0]==404
   draft=json.loads(ok(base,other)[1])['active']
   def find(nodes,id):
    for node in nodes:
     if node['id']==id:return node
     if node['kind']=='group':
      found=find(node['children'],id)
      if found:return found
   find(draft['nodes'],'park')['visible']=False;ok(base,other,'PUT',draft)
   assert call(base,info(other,'park'))[0]==400 and names(info(p,'park'))==['Map park']
   # Expressions can create a visible symbol from transparent base paint,
   # then hide that exact feature without leaking its properties in a hit.
   places=find(draft['nodes'],'places');places['style']['point']=[0,0,0,0];places['style']['radius']=0
   places['style']['expressions']={'point':{'op':'literal','value':[1,0,0,1]},'radius':{'op':'literal','value':10}}
   ok(base,other,'PUT',draft);assert names(info(other,'places'))==['Visible café']
   places['style']['expressions']['opacity']={'op':'match','input':{'kind':'field','field':'name'},'branches':[{'key':'Visible café','value':0}],'fallback':1}
   ok(base,other,'PUT',draft);assert names(info(other,'places'))==[] and names(info(p,'places'))==['Visible café']
   print('FEATURE INFO EXPRESSION PASS: dynamic visible symbol and opacity-hidden PostGIS feature excluded; project isolated')
   print('FEATURE INFO PASS: WMS 1.1.1/1.3.0, UTM/GK axes, pixel PNG, PostGIS inherited filter, GeoJSON hole/feature zoom, 24 paginated rows, hidden/secret exclusion and project isolation')
   out.mkdir(parents=True,exist_ok=True)
   subprocess.run(['node',str(repo/'tests/feature_info_browser_smoke.mjs'),base,str(out)],check=True,timeout=100)
  except Exception:
   print(log.read_text(errors='replace')[-6000:],file=sys.stderr);raise
  finally:
   proc.terminate();proc.wait(timeout=10)
