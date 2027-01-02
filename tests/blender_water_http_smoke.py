"""Local no-network HTTP fixture: flat and explicit water, raster and Cycles CPU.
python3 tests/blender_water_http_smoke.py BIN OUT [BLENDER]
"""
import json, math, os, socket, subprocess, sys, time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen
from PIL import Image, ImageChops, ImageStat
binary,out=(Path(p).resolve() for p in sys.argv[1:3]);blender=Path(sys.argv[3] if len(sys.argv)>3 else '/usr/bin/blender').resolve();out.mkdir(parents=True,exist_ok=True)
def write(name,value): (out/name).write_text(json.dumps(value),encoding='utf-8')
def lonlat(x,y): return [math.degrees(x/6378137),math.degrees(math.atan(math.sinh(y/6378137)))]
def polygon(points,props): return {'type':'FeatureCollection','features':[{'type':'Feature','properties':props,'geometry':{'type':'Polygon','coordinates':[[lonlat(*p) for p in points]]}}]}
span=2*20037508.342789244/(2**15);x=span*.4
write('water.geojson',polygon([(x,-span*1.5),(span*1.5,-span*1.5),(span*1.5,span*.5),(x,span*.5),(x,-span*1.5)],{'natural':'water'}))
write('base.geojson',polygon([(-span,-span*2),(span*2,-span*2),(span*2,span),(-span,span),(-span,-span*2)],{}))
def layer(name,src,color,kind):
 return {'id':name,'title':name,'kind':'geojson','path':src+'.geojson','visible':True,'style':{'fill':[*color,1],'generalize':False,'scene3d':{'role':'ground','source_detail':True,'material':{'kind':kind,'roughness':.23,'normal_strength':.65}}}}
write('open-water.geojson',polygon([(-span*3,-span*3),(span*3,-span*3),(span*3,span*3),(-span*3,span*3),(-span*3,-span*3)],{'natural':'water'}))
no_shelf=layer('no-shelf','water',[.12,.33,.50],'water')
no_shelf['style']['scene3d']['material']['water_shelf_m']=0
write('config.json',{'renderer':'cpu','layers':[layer('base','base',[.55,.47,.35],'neutral'),layer('flat','water',[.12,.33,.50],'neutral'),layer('optical','water',[.12,.33,.50],'water'),no_shelf,layer('open-optical','open-water',[.12,.33,.50],'water')]})
subprocess.run(['gdal_create','-q','-of','GTiff','-ot','Float32','-outsize','128','128','-burn','0','-a_srs','EPSG:4326','-a_ullr','-.05','.05','.1','-.1',str(out/'dem.tif')],check=True)
write('dem-registry.json',[{'id':'fixture','title':'Synthetic DTM','path':'dem.tif','target_epsg':32631,'units':'metres','surface_kind':'dtm'}])
with socket.socket() as sock:
 sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')};env.update(MAP_CONFIG=str(out/'config.json'),MAP_DEM_CONFIG=str(out/'dem-registry.json'),MAP_RENDERER='cpu',MAP_OBLIQUE_BACKEND='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(out/'projects'),MAP_AI_ENABLE='0',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json',MAP_DISK_TILE_CACHE_MODE='off',MAP_REQUIRE_HARDWARE_GPU='0',MAP_BLENDER_ENABLE='1',MAP_BLENDER_DEVICE='cpu',MAP_BLENDER_EXECUTABLE=str(blender),MAP_BLENDER_TIMEOUT_SECS='180',TMPDIR=str(out))
base=f'http://127.0.0.1:{port}';headers={}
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
  for engine in ('raster','cycles'):
   for material in ('flat','optical'):
    name=engine+'-'+material
    params={'dem':'registry:fixture','renderer':engine,'blender_samples':4,'blender_denoise':'false','sensor':'none','lighting':'day','tilt':0,'azimuth':135,'layers':'base,'+material}
    url=base+'/tiles3d/15/16384/16384.png?'+urlencode(params)
    with urlopen(url,timeout=240) as r:
     assert r.status==200;headers[name]=dict(r.headers);raw=r.read();(out/(name+'.png')).write_bytes(raw)
  # The user-reported z14 stripe field is reproduced by a full offshore
  # surface without any source shoreline. No strong spectral peak may
  # survive at the former 132 m or 437 m sinusoid wavelengths.
  params={'dem':'off','renderer':'cycles','blender_samples':8,'blender_denoise':'false','sensor':'none','lighting':'day','tilt':0,'azimuth':135,'layers':'open-optical'}
  with urlopen(base+'/tiles3d/14/8192/8192.png?'+urlencode(params),timeout=240) as r:
   assert r.status==200;(out/'offshore-z14.png').write_bytes(r.read())
  params={'dem':'registry:fixture','renderer':'cycles','blender_samples':4,'blender_denoise':'false','sensor':'none','lighting':'day','tilt':0,'azimuth':135,'layers':'base,no-shelf'}
  with urlopen(base+'/tiles3d/15/16384/16384.png?'+urlencode(params),timeout=240) as r:
   assert r.status==200;(out/'cycles-no-shelf.png').write_bytes(r.read())
 finally:
  proc.terminate();proc.wait(timeout=15)
metrics={}
for engine in ('raster','cycles'):
 a=Image.open(out/(engine+'-flat.png')).convert('RGBA');b=Image.open(out/(engine+'-optical.png')).convert('RGBA')
 assert a.size==b.size==(256,256)
 delta=ImageChops.difference(a.convert('RGB'),b.convert('RGB'))
 detail=ImageStat.Stat(delta.crop((140,35,235,220))).mean;ground=ImageStat.Stat(delta.crop((10,20,75,235))).mean
 shore=ImageStat.Stat(b.crop((104,35,108,220))).mean;off=ImageStat.Stat(b.crop((140,35,235,220))).mean
 metrics[engine]={'offshore_difference':detail,'land_difference':ground,'shore_rgba':shore,'offshore_rgba':off}
 assert sum(detail)>3,(engine,metrics)
 assert sum(ground)<sum(detail), (engine,metrics)
 assert shore[1]/max(1,shore[2])>off[1]/max(1,off[2]),(engine,metrics)
# Absolute amplitude in luminance DN after subtracting DC. The directional
# components from the previous periodic broad waves must be absent.
crop=Image.open(out/'offshore-z14.png').convert('L').crop((32,32,224,224))
values=list(crop.getdata());mean=sum(values)/len(values);mpp=2*20037508.342789244/(256*2**14)
amps=[]
for period,angle in [(132.,.27),(437.,1.76)]:
 cos_sum=sin_sum=0.
 for i,value in enumerate(values):
  y,x=divmod(i,crop.width);phase=math.tau*mpp*(x*math.cos(angle)-y*math.sin(angle))/period
  cos_sum+=(value-mean)*math.cos(phase);sin_sum+=(value-mean)*math.sin(phase)
 amps.append(2*math.hypot(cos_sum,sin_sum)/len(values))
assert max(amps)<2.5,amps
without=Image.open(out/'cycles-no-shelf.png').convert('RGB');with_shelf=Image.open(out/'cycles-optical.png').convert('RGB')
shore_off=ImageStat.Stat(without.crop((104,35,108,220))).mean;shore_on=ImageStat.Stat(with_shelf.crop((104,35,108,220))).mean
assert shore_on[1]/max(1,shore_on[2])>shore_off[1]/max(1,shore_off[2])+0.02,(shore_on,shore_off)
metrics['offshore_former_period_amplitudes_dn']=amps
metrics['cycles_shelf_enabled_disabled_rgb']=[shore_on,shore_off]
records=[]
for line in (out/'server.log').read_text().splitlines():
 try:f=json.loads(line).get('fields',{})
 except ValueError:continue
 if f.get('message')=='blender_worker_complete':records.append(f)
if any('water_materials' in f for f in records):
 assert any(f.get('water_materials',0)>0 and f.get('shore_mode')=='source_boundary_proximity_not_depth' for f in records),records
write('metrics.json',{'pixels':metrics,'headers':headers,'worker':records});print(json.dumps(metrics,indent=2))
