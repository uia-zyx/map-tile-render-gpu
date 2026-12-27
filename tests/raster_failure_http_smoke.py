"""Real GDAL data, startup with missing raster, strict/tolerant API and refresh.
Only disposable fixture files are changed. No source path or raw GDAL text is
returned in diagnostics. Both ordinary CPU scheduling policies are exercised.
"""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.error,urllib.parse,urllib.request,zipfile
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve()
repo=pathlib.Path(__file__).resolve().parents[1]
z=14;lon=37.6;lat=55.7;n=1<<z
x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)*n/2)
half=20037508.342789244;span=2*half/n
bbox=[-half+x*span,half-(y+1)*span,-half+(x+1)*span,half-y*span]
style={'fill':[0,1,0,1],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0,'generalize':False}
ids=['good','imagery','shade','foreground']
def render_path(prefix=''):return f'{prefix}/composite/{z}/{x}/{y}.png'
def query(path,**p):return path+'?'+urllib.parse.urlencode(p)
def png(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
def call(base,path,method='GET',body=None):
 request=urllib.request.Request(base+path,method=method,data=json.dumps(body).encode() if body is not None else None,headers={'Content-Type':'application/json'})
 try:
  with urllib.request.urlopen(request,timeout=65) as result:return result.status,result.headers,result.read()
 except urllib.error.HTTPError as error:return error.code,error.headers,error.read()
def fixture(root):
 (root/'foreground.geojson').write_text(json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','properties':{},'geometry':{'type':'LineString','coordinates':[[37.58,55.69],[37.62,55.71]]}}]}))
 (root/'ground.geojson').write_text(json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','properties':{},'geometry':{'type':'Polygon','coordinates':[[[37,55],[38,55],[38,56],[37,56],[37,55]]]}}]}))
 # Native GDAL georeferences real image and DEM fixtures beyond the tile edge.
 a,b,c,d=bbox
 Image.new('RGB',(32,32),(25,60,220)).save(root/'source.png')
 im=Image.new('L',(32,32));im.putdata([30+i%32+i//32 for i in range(1024)]);im.save(root/'dem.png')
 for name,out,extra in [('source','valid.tif',[]),('dem','valid-dem.tif',['-ot','Float32'])]:
  subprocess.run(['gdal_translate','-q','-of','GTiff','-a_srs','EPSG:3857','-a_ullr',str(a-span),str(d+span),str(c+span),str(b-span),*extra,str(root/(name+'.png')),str(root/out)],check=True)
 (root/'empty.tif').write_bytes(b'')
 (root/'broken.tif').write_bytes(b'unknown nonempty invalid raster; must remain fatal')
 cfg={'renderer':'cpu','layers':[{'id':'good','title':'Ground','kind':'geojson','path':'ground.geojson','style':style},{'id':'imagery','title':'Image fixture','kind':'raster','path':'missing.tif'},{'id':'shade','title':'Hillshade fixture','kind':'hillshade','path':'empty.tif','opacity':0.5},{'id':'foreground','title':'Foreground','kind':'geojson','path':'foreground.geojson','style':{**style,'stroke':[1,1,0,1],'width':5}},{'id':'broken','title':'Invalid raster','kind':'raster','path':'broken.tif'}]}
 (root/'config.json').write_text(json.dumps(cfg))

def check(prefetch):
 with tempfile.TemporaryDirectory() as work:
  root=pathlib.Path(work);fixture(root)
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
  env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_PATTERNS_DIR=str(root/'patterns'),MAP_CPU_RASTER_PREFETCH=str(prefetch),MAP_CPU_THREADS='4',MAP_WEB_DIST=str(repo/'web/dist'))
  with (root/'server.log').open('wb') as log:
   proc=subprocess.Popen([str(binary)],cwd=repo,env=env,stdout=log,stderr=subprocess.STDOUT)
   try:
    for _ in range(150):
     try:
      if call(base,'/healthz')[0]==200:break
     except OSError:pass
     assert proc.poll() is None,'server failed at startup with known missing raster';time.sleep(.1)
    else:raise AssertionError('renderer readiness')
    def strict(layer_ids,prefix=''):
     return call(base,query(render_path(prefix),layers=','.join(layer_ids),renderer='cpu'))
    def partial(layer_ids,prefix='',fresh=True):
     return call(base,render_path(prefix),'POST',{'layers':[{'id':i} for i in layer_ids],'renderer':'cpu','recover_sources':True,'fresh':fresh})
    def receipt(headers,prefix=''):
     status,h,data=call(base,prefix+'/diagnostics/'+headers['X-Map-Diagnostic']);assert status==200 and h['Cache-Control']=='no-store';assert all(name.encode() not in data for name in ['missing.tif','empty.tif',str(root),'gdalwarp']);return json.loads(data)
    # Native healthy reference must stay pixel-identical under omission.
    code,h,healthy=strict(['good','foreground']);assert code==200
    code,h,b=partial(ids);assert code==200 and h['X-Map-Partial']=='true' and h['Cache-Control']=='no-store';assert png(b).tobytes()==png(healthy).tobytes()
    r=receipt(h);assert r['requested']==4 and r['rendered']==2 and not r['all_failed'];assert {i['layer_id']:i['code'] for i in r['issues']}=={'imagery':'raster_unavailable','shade':'raster_empty'}
    assert all(i['source_alias'] is None and i['mask_source_id'] is None for i in r['issues'])
    assert strict(ids)[0]>=400
    # Invalid request or opaque GDAL failure must never become partial.
    code,h,error=partial(['good','imagery','broken']);body=json.loads(error)
    assert code==500 and body['code']=='internal_error' and body['stage']=='raster_source' and body['layer_id']=='broken',body
    assert {i['layer_id']:i['code'] for i in body['omitted_sources']}=={'imagery':'raster_unavailable'},body
    assert h.get('X-Map-Partial') is None and h.get('X-Map-Cache') is None
    assert all(v.encode() not in error for v in ['broken.tif','missing.tif',str(root),'gdalwarp'])
    assert partial(['unknown'])[0]==400
    code,h,b=partial(['imagery','shade']);assert code==200 and receipt(h)['all_failed'] and png(b).getchannel('A').getextrema()==(0,0)
    wms=query('/wms',SERVICE='WMS',VERSION='1.3.0',REQUEST='GetMap',CRS='EPSG:3857',BBOX=','.join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS=','.join(ids),STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',renderer='cpu')
    assert call(base,wms)[0]>=400
    meta=query(f'/metatiles/{z}/{x//2*2}/{y//2*2}.png',layers=','.join(ids),renderer='cpu',span=2)
    assert call(base,meta)[0]>=400
    exp={'zoom':z,'tile_range':{'x_min':x,'x_max':x,'y_min':y,'y_max':y},'layers':[{'id':i} for i in ids],'renderer':'cpu','shared_declutter':{'buffer':4,'priorities':list(range(len(ids)))}}
    code,h,data=call(base,'/exports/xyz','POST',exp)
    if code==200:
     with zipfile.ZipFile(io.BytesIO(data)) as archive:
      m=json.loads(archive.read('manifest.json'));assert m['complete'] is False and m['written_tiles']==0 and not any(i.endswith('.png') for i in archive.namelist())
    else:assert code>=400
    # The source reappears while the process remains live. Fresh bypasses
    # both the complete composite cache AND individual raster layer caches.
    (root/'missing.tif').write_bytes((root/'valid.tif').read_bytes());(root/'empty.tif').write_bytes((root/'valid-dem.tif').read_bytes())
    code,h,restored=partial(ids);assert code==200 and 'X-Map-Partial' not in h and png(restored).tobytes()!=png(healthy).tobytes()
    assert strict(ids)[2]==restored
    (root/'missing.tif').unlink();(root/'empty.tif').write_bytes(b'')
    # Warm full and layer caches cannot hide a new failure on explicit retry.
    code,h,b=partial(ids);assert code==200 and h['X-Map-Partial']=='true';assert receipt(h)['rendered']==2 and png(b).tobytes()==png(healthy).tobytes()
    assert strict(ids)[0]>=400,'fresh partial failure reused stale per-layer PNG'
    (root/'missing.tif').write_bytes((root/'valid.tif').read_bytes());(root/'empty.tif').write_bytes((root/'valid-dem.tif').read_bytes())
    code,h,b=partial(ids);assert code==200 and 'X-Map-Partial' not in h and png(b).tobytes()==png(restored).tobytes()
    print(f'RASTER FAILURE PASS: prefetch switch {prefetch}, missing/empty startup, native GDAL restoration, exact healthy PNG, fresh layer/cache, strict WMS/metatile/ZIP, opaque error fatal')
   finally:proc.terminate();proc.wait(timeout=10)
for policy in [0,1]:check(policy)
