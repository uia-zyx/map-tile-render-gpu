"""Actual mapped lamp and building fixture through ordinary Blender XYZ.

python3 tests/blender_night_http_smoke.py BIN OUT [BLENDER]
No network, no physical GPU. Pillow and gdal_create required.
"""
import json, math, os, socket, subprocess, sys, time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen
from PIL import Image, ImageChops, ImageStat

binary,out=(Path(p).resolve() for p in sys.argv[1:3])
blender=Path(sys.argv[3] if len(sys.argv)>3 else '/usr/bin/blender').resolve()
out.mkdir(parents=True,exist_ok=True)
def write(name,value):(out/name).write_text(json.dumps(value),encoding='utf-8')
def ll(x,y):return [math.degrees(x/6378137),math.degrees(math.atan(math.sinh(y/6378137)))]
def box(a,b,c,d,props):return {'type':'Feature','properties':props,'geometry':{'type':'Polygon','coordinates':[[ll(x,y) for x,y in [(a,b),(c,b),(c,d),(a,d),(a,b)]]]}}
def point(x,y):return {'type':'Feature','properties':{'highway':'street_lamp'},'geometry':{'type':'Point','coordinates':ll(x,y)}}
z=18;n=2**(z-1);span=2*20037508.342789244/(2**z)
def layer(name,features,color,scene=None):
 write(name+'.geojson',{'type':'FeatureCollection','features':features})
 return {'id':name,'title':name,'kind':'geojson','path':name+'.geojson','visible':True,
 'style':{'fill':[*color,1],'point':[*color,1],'generalize':False,'scene3d':{'source_detail':True,**(scene or {})}}}
layers=[
 layer('base',[box(-span,-2*span,2*span,span,{})],[.55,.52,.45],{'role':'ground'}),
 layer('buildings',[box(x-5,y-7,x+5,y+7,{'building':'yes','height':9}) for x in (20,48,82,126) for y in (-20,-48,-82,-126)],[.55,.33,.23],{'role':'building','fixed_height_m':9}),
 layer('lamps',[point(x,-64) for x in (18,48,86,126)],[.5,.5,.5],{'role':'auto','assets':{'asset':'streetlight','placement':'points','spacing_m':12,'height_m':6,'seed':4,'min_zoom':15,'detail_zoom':18}}),
]
write('config.json',{'renderer':'cpu','layers':layers})
subprocess.run(['gdal_create','-q','-of','GTiff','-ot','Float32','-outsize','128','128','-burn','100','-a_srs','EPSG:4326','-a_ullr','-.05','.05','.05','-.05',str(out/'dem.tif')],check=True)
write('dem-registry.json',[{'id':'fixture','title':'Synthetic DTM','path':'dem.tif','target_epsg':32631,'units':'metres','surface_kind':'dtm'}])
with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
env.update(MAP_CONFIG=str(out/'config.json'),MAP_DEM_CONFIG=str(out/'dem-registry.json'),MAP_RENDERER='cpu',MAP_OBLIQUE_BACKEND='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(out/'projects'),MAP_AI_ENABLE='0',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json',MAP_DISK_TILE_CACHE_MODE='off',MAP_REQUIRE_HARDWARE_GPU='0',MAP_BLENDER_ENABLE='1',MAP_BLENDER_DEVICE='cpu',MAP_BLENDER_EXECUTABLE=str(blender),MAP_BLENDER_TIMEOUT_SECS='180',TMPDIR=str(out))
base=f'http://127.0.0.1:{port}';headers={};imgs={}
def get(name,**settings):
 params={'dem':'registry:fixture','renderer':'cycles','blender_samples':48,'blender_denoise':'false','sensor':'none','tilt':0,'azimuth':135,'layers':'base,buildings,lamps',**settings}
 with urlopen(base+f'/tiles3d/{z}/{n}/{n}.png?'+urlencode(params),timeout=240) as r:
  assert r.status==200;headers[name]=dict(r.headers);raw=r.read();(out/(name+'.png')).write_bytes(raw)
 im=Image.open(out/(name+'.png')).convert('RGB');assert im.size==(256,256);imgs[name]=im
with (out/'server.log').open('wb') as log:
 proc=subprocess.Popen([str(binary)],cwd=out,env=env,stdout=log,stderr=subprocess.STDOUT)
 try:
  for i in range(500):
   assert proc.poll() is None
   try:
    with urlopen(base+'/healthz',timeout=1) as r:
     if json.load(r)['status']=='ok':break
   except OSError:pass
   time.sleep(.1)
  else:raise AssertionError('renderer not ready')
  get('day',lighting='day')
  get('dark',lighting='night',artificial_light=0)
  get('night',lighting='night',artificial_light=100)
  get('sun-east',lighting='day',sun_azimuth=90,sun_elevation=25)
  get('sun-west',lighting='day',sun_azimuth=270,sun_elevation=25)
  get('sky-day',lighting='day',sky_model='nishita',sky_strength=100,blender_advanced=json.dumps({'adaptive':{'enabled':True,'threshold_milli':20,'min_samples':4}}))
  get('sky-night',lighting='night',artificial_light=0,sky_model='nishita')
  get('film-night',lighting='night',artificial_light=100,sensor='optical',gsd_cm=15,haze=0,noise=20,noise_kind=1,gamma=85,shadows=-40,exposure=-80,saturation=70)
 finally:
  proc.terminate();proc.wait(timeout=15)
mean=lambda img:ImageStat.Stat(img.convert('L')).mean[0]
mae=lambda a,b:sum(ImageStat.Stat(ImageChops.difference(a,b)).mean)/3
dark,nite=imgs['dark'].convert('L'),imgs['night'].convert('L')
bright=sum(b>a+8 for a,b in zip(dark.getdata(),nite.getdata()))
metrics={'day_mean':mean(imgs['day']),'dark_mean':mean(imgs['dark']),'night_mean':mean(imgs['night']),
 'lit_pixels':bright,'sun_direction_delta':mae(imgs['sun-east'],imgs['sun-west'])}
assert metrics['dark_mean']<metrics['day_mean']*.1,metrics
assert bright>100 and metrics['night_mean']>metrics['dark_mean'],metrics
assert metrics['sun_direction_delta']>1,metrics
assert headers['sky-day']['x-map-3d-sky']=='nishita' and headers['sky-night']['x-map-3d-sky']=='uniform',headers
assert headers['sky-day']['x-map-3d-blender-settings'] and mae(imgs['day'],imgs['sky-day'])>1
assert mae(imgs['dark'],imgs['sky-night'])<1
assert mean(imgs['film-night'])<metrics['day_mean']*.2 and mae(imgs['night'],imgs['film-night'])>.5
records=[]
for line in (out/'server.log').read_text().splitlines():
 try:f=json.loads(line).get('fields',{})
 except ValueError:continue
 if f.get('message')=='blender_worker_complete':records.append(f)
assert any(f.get('night_street_lamps',0)>0 and f.get('night_entrance_faces',0)>0 for f in records),records
assert headers['dark']['x-map-3d-artificial-light']=='off' and headers['night']['x-map-3d-artificial-light'].startswith('source-apertures')
write('metrics.json',{'pixels':metrics,'headers':headers,'worker':records});print(json.dumps(metrics,indent=2))
