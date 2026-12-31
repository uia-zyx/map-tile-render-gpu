"""Render a comparison gallery from actual local RustMap HTTP PNGs.
No imagery synthesis outside the renderer; only assemble returned XYZ tiles.
Usage: python gallery.py http://127.0.0.1:8082 /tmp/monaco-gallery [--span 2]
"""
import argparse, io, json, math, time, urllib.parse, urllib.request, urllib.error, hashlib, re
from pathlib import Path
from regional_sources import atomic_json,sha,checked_bbox
from PIL import Image,ImageDraw,ImageFont
p=argparse.ArgumentParser();p.add_argument('base');p.add_argument('out');p.add_argument('--span',type=int,choices=[2,4],default=2);p.add_argument('--prefix',default='');p.add_argument('--zoom',type=int);p.add_argument('--lon',type=float);p.add_argument('--lat',type=float);p.add_argument('--dem',default='registry:region-copdem');p.add_argument('--manifest',type=Path);p.add_argument('--imagery-layer',help='Optional saved GeoTIFF layer id for hybrid comparisons');p.add_argument('--variants',help='Comma-separated variant IDs, default: all');args=p.parse_args()
out=Path(args.out).resolve();out.mkdir(parents=True,exist_ok=True)
if any(x.is_symlink() for x in out.iterdir()):raise SystemExit('Refusing symlinked gallery output')
candidates=[args.manifest] if args.manifest else [out.parent/'manifest.json',Path(__file__).resolve().parent/'work'/'manifest.json']
manifest_path=next((x for x in candidates if x.is_file()),None)
if manifest_path is None:raise SystemExit('Provide the prepared regional fixture --manifest work/manifest.json')
manifest=json.loads(manifest_path.read_text(encoding='utf-8'));bounds=checked_bbox(manifest['bbox']);source_sha=manifest['source']['osm']['sha256'];camera=manifest['camera']
if args.lon is None:args.lon=camera['lon']
if args.lat is None:args.lat=camera['lat']
if args.zoom is None:args.zoom=max(18,camera['zoom']) if source_sha=='9f15a769c9d95ca453044715339aa6b60498ac6715c2df13e8f0036840b47249' else camera['zoom']
if not 1<=args.zoom<=22 or not (bounds[0]<args.lon<bounds[2] and bounds[1]<args.lat<bounds[3]):p.error('Camera must be within prepared regional bbox; zoom 1..22')
def tile(lon,lat,z):
 n=2**z
 return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
x,y=tile(args.lon,args.lat,args.zoom);x=(x//2)*2;y=(y//2)*2
if args.span==4:x-=2;y-=2
# The examples intentionally share camera/geography within each comparison.
common=dict(gsd_latitude=args.lat,azimuth=135,fallback_height=10,dem=args.dem,lighting='day',sensor='none',gsd_cm=100,blur=0,haze=0,noise=0,noise_kind=0,motion=0,motion_angle=0)
variants=[
 ('01-3d-day','3D render - day',dict(tilt=45)),
 ('02-3d-night','3D render - night',dict(tilt=45,lighting='night')),
 ('03-orthogonal','Nadir - no optical effects',dict(tilt=0)),
 ('04-optical-fine','Color optics - 0.1 m/px',dict(tilt=0,sensor='optical',gsd_cm=10,blur=1,haze=5,noise=2,noise_kind=2)),
 ('05-optical-07','Color optics - 0.7 m/px',dict(tilt=0,sensor='optical',gsd_cm=70,blur=2,haze=8,noise=3,noise_kind=2)),
 ('06-optical-143','Color optics - 0.7 px/m',dict(tilt=0,sensor='optical',gsd_cm=143,blur=2,haze=10,noise=4,noise_kind=1,contrast=110)),
 ('07-pan','Panchromatic - clean 1 m/px',dict(tilt=0,sensor='pan',gsd_cm=100)),
 ('08-pan-coarse','Panchromatic - 0.1 px/m',dict(tilt=0,sensor='pan',gsd_cm=1000,blur=4,haze=10,noise=10,noise_kind=3)),
 ('09-haze','Color optics - haze and shot noise',dict(tilt=0,sensor='optical',gsd_cm=143,blur=3,haze=35,noise=8,noise_kind=2)),
 ('10-pixel','Pixel art - 2 m/px',dict(tilt=30,sensor='pixel',gsd_cm=200,blur=0,haze=0,noise=0,noise_kind=0)),
 ('11-relief','Terrain - 60 degrees',dict(tilt=60)),
 ('12-night-optical','Night optics - grain',dict(tilt=30,sensor='optical',lighting='night',gsd_cm=100,blur=2,haze=5,noise=7,noise_kind=1)),
 ('13-mono','Clean monochrome - unfiltered',dict(tilt=0,sensor='mono')),
 ('14-pan-070','Panchromatic - 0.7 m/px clean',dict(tilt=0,sensor='pan',gsd_cm=70)),
 ('15-pan-143','Panchromatic - 0.7 px/m clean',dict(tilt=0,sensor='pan',gsd_cm=143)),
 ('16-pan-blur','Panchromatic - 0.7 m/px blur',dict(tilt=0,sensor='pan',gsd_cm=70,blur=4)),
 ('17-pan-motion','Panchromatic - 0.7 m/px motion',dict(tilt=0,sensor='pan',gsd_cm=70,motion=6,motion_angle=35)),
 ('18-pan-vibration','Panchromatic - sensor vibration',dict(tilt=0,sensor='pan',gsd_cm=70,motion=3,motion_angle=90,blur=1)),
 ('19-pan-noise','Panchromatic - 0.7 m/px grain',dict(tilt=0,sensor='pan',gsd_cm=70,noise=8,noise_kind=2)),
 ('20-pan-combined','Panchromatic - motion and noise',dict(tilt=0,sensor='pan',gsd_cm=143,motion=4,motion_angle=135,blur=2,haze=5,noise=7,noise_kind=1)),
 ('21-aa-performance','3D - performance sampling',dict(tilt=45,quality='performance')),
 ('22-aa-high','3D - high antialiasing',dict(tilt=45,quality='high')),
 ('23-light-hard','3D - hard geometry shadows',dict(tilt=30,light_quality=1,ambient=50,ao=0,shadow=80,shadow_softness=0)),
 ('24-light-soft','3D - soft shadows and AO',dict(tilt=30,light_quality=2,ambient=50,ao=60,shadow=70,shadow_softness=4)),
 ('25-cloudy','Color optics - clouds and shadows',dict(tilt=0,sensor='optical',gsd_cm=70,weather='cloudy',weather_intensity=75)),
 ('26-fog','Color optics - fog',dict(tilt=0,sensor='optical',gsd_cm=70,weather='fog',weather_intensity=80)),
 ('27-rain','Color optics - rain',dict(tilt=30,sensor='optical',gsd_cm=70,weather='rain',weather_intensity=78)),
 ('28-snow','Panchromatic - winter snow',dict(tilt=30,sensor='pan',gsd_cm=70,season='winter',weather='snow',weather_intensity=85)),
 ('29-autumn','Autumn - 3D PNG',dict(tilt=30,season='autumn')),
 ('30-spring','Spring - 3D PNG',dict(tilt=30,season='spring')),
 ('35-optical-contrast','Color optics - contrast / exposure',dict(tilt=0,sensor='optical',gsd_cm=70,blur=1,contrast=120,exposure=-10,saturation=85)),
 ('37-optical-calibrated','Color simulation - 0.7 m/px, mild optics',dict(tilt=0,sensor='optical',gsd_cm=70,blur=1,haze=2,noise=2,noise_kind=2,contrast=128,exposure=-10,saturation=95)),
 ('41-pan-calibrated','Pan simulation - 0.7 m/px, mild optics',dict(tilt=0,sensor='pan',gsd_cm=70,blur=1,haze=2,noise=2,noise_kind=2,contrast=128,exposure=-10))]
if args.imagery_layer:
 if not re.fullmatch(r'[A-Za-z0-9_-]{1,80}',args.imagery_layer):p.error('Invalid imagery layer id')
 variants.extend([
  ('31-hybrid-rgb','Hybrid: actual imagery + generated 3D, RGB',dict(tilt=0,imagery=args.imagery_layer,sensor='optical',gsd_cm=70,blur=2,haze=8,noise=3,noise_kind=2)),
  ('32-hybrid-mono','Hybrid: actual imagery + generated 3D, monochrome 0.7 m/px',dict(tilt=0,imagery=args.imagery_layer,sensor='pan',gsd_cm=70)),
  ('33-hybrid-weather','Hybrid: actual imagery + clouds and generated 3D',dict(tilt=0,imagery=args.imagery_layer,sensor='optical',gsd_cm=70,weather='cloudy',weather_intensity=75)),
  ('34-hybrid-oblique','Hybrid: real imagery under oblique 3D',dict(tilt=45,imagery=args.imagery_layer)),
  ('36-hybrid-contrast','Hybrid: contrast / exposure, same sensor',dict(tilt=0,imagery=args.imagery_layer,sensor='optical',gsd_cm=70,blur=1,contrast=120,exposure=-10,saturation=85)),
  ('38-hybrid-calibrated','Hybrid: 0.7 m/px, same mild optics',dict(tilt=0,imagery=args.imagery_layer,sensor='optical',gsd_cm=70,blur=1,haze=2,noise=2,noise_kind=2,contrast=128,exposure=-10,saturation=95)),
  ('39-hybrid-roof-rgb','Hybrid roof projection, RGB 0.7 m/px',dict(tilt=0,imagery=args.imagery_layer,imagery_roofs='true',sensor='optical',gsd_cm=70,blur=1,haze=2,noise=2,noise_kind=2,contrast=128,exposure=-10,saturation=95)),
  ('40-hybrid-roof-mono','Hybrid roof projection, pan 0.7 m/px',dict(tilt=0,imagery=args.imagery_layer,imagery_roofs='true',sensor='pan',gsd_cm=70,blur=1,haze=2,noise=2,noise_kind=2,contrast=128,exposure=-10)),
  ('42-hybrid-roof-paired','Hybrid roof projection, same V10 RGB filter',dict(tilt=0,imagery=args.imagery_layer,imagery_roofs='true',sensor='optical',gsd_cm=70,blur=2,haze=8,noise=3,noise_kind=2))])
if args.variants:
 selected=set(args.variants.split(','));unknown=selected-{v[0] for v in variants}
 if unknown: p.error('Unknown variants '+', '.join(sorted(unknown)))
 variants=[v for v in variants if v[0] in selected]
with urllib.request.urlopen(args.base.rstrip('/')+'/tiles3d/capabilities',timeout=30) as resp:
 caps=json.load(resp)
if not caps.get('enabled') or not caps.get('sensor',{}).get('synthetic'):
 raise SystemExit('Current runtime does not expose experimental 3D/synthetic sensor capability.')
if any(v[2].get('sensor')=='mono' for v in variants) and 'mono' not in caps.get('sensor',{}).get('modes',[]):raise SystemExit('Native runtime does not advertise pure monochrome mode; use integrated current build.')
NOTICE='© OpenStreetMap contributors (ODbL 1.0), https://www.openstreetmap.org/copyright. Produced using Copernicus WorldDEM-30 © DLR e.V. 2010-2014 and © Airbus Defence and Space GmbH 2014-2018 provided under COPERNICUS by the European Union and ESA; all rights reserved. The organisations in charge of the Copernicus programme by law or by delegation do not incur any liability for any use of the Copernicus WorldDEM-30.'
if args.imagery_layer and manifest.get('source',{}).get('imagery',{}).get('attribution'):NOTICE+=' | '+manifest['source']['imagery']['attribution']
(out/'ATTRIBUTION.txt').write_text('Synthetic scene render, not satellite observations.\n'+NOTICE+'\n',encoding='utf-8')
def request(xx,yy,params):
 url=args.base.rstrip('/')+args.prefix+f'/tiles3d/{args.zoom}/{xx}/{yy}.png?'+urllib.parse.urlencode(params)
 start=time.perf_counter()
 try: response=urllib.request.urlopen(url,timeout=180)
 except urllib.error.HTTPError as e:raise RuntimeError(f'HTTP {e.code}: '+e.read(1024).decode('utf-8','replace')) from e
 with response as r:
  data=r.read(8*1024*1024+1);header={k.lower():v for k,v in r.headers.items()}
  if len(data)>8*1024*1024 or not data.startswith(b'\x89PNG\r\n\x1a\n'):raise RuntimeError('invalid PNG response')
  if header.get('x-map-3d-terrain')!='dem':raise RuntimeError('real DEM not confirmed by server')
  if not header.get('x-map-3d-backend'):raise RuntimeError('3D backend not confirmed by server')
  if params.get('imagery'):
   wanted='georeferenced-raster-drape-with-simulated-sensor' if params['sensor']!='none' else 'georeferenced-raster-drape'
   if header.get('x-map-imagery')!=wanted:raise RuntimeError('real imagery drape not confirmed')
  elif params['sensor']!='none' and header.get('x-map-imagery')!='synthetic-scene-not-satellite':raise RuntimeError('synthetic camera mode not confirmed')
 im=Image.open(io.BytesIO(data)).convert('RGBA')
 if im.size!=(256,256):raise RuntimeError(('invalid tile dimensions',im.size))
 return im,{'x':xx,'y':yy,'ms':(time.perf_counter()-start)*1000,'backend':header.get('x-map-3d-backend'),'cache':header.get('x-map-3d-cache'),'terrain':header.get('x-map-3d-terrain'),'sensor':header.get('x-map-imagery'),'aa_samples':header.get('x-map-3d-aa-samples'),'detail_profile':header.get('x-map-3d-detail-profile'),'effective_projected_gsd_m':header.get('x-map-3d-gsd-effective-projected-m'),'effective_ground_gsd_m':header.get('x-map-3d-gsd-effective-ground-m'),'source_ground_gsd_m':header.get('x-map-3d-gsd-source-ground-m'),'gsd_limit':header.get('x-map-3d-gsd-limit'),'sha256':hashlib.sha256(data).hexdigest()}
results=[]
catalog_path=out/'catalog.json';entries={}
if catalog_path.exists():
 previous=json.loads(catalog_path.read_text(encoding='utf-8'))
 if previous.get('source_sha256')!=source_sha or previous.get('bbox')!=bounds:
  raise SystemExit('Gallery belongs to another regional fixture; choose a fresh output directory')
 for item in previous.get('items',[]):
  file=item.get('file','')
  if not re.fullmatch(r'[A-Za-z0-9._-]+\.png',file):continue
  path=out/file
  if path.parent==out and path.is_file() and not path.is_symlink() and sha(path)==item.get('sha256'):entries[item['id']]=item

def publish_catalog():
 atomic_json(catalog_path,{'version':1,'synthetic':True,'source_sha256':source_sha,'bbox':bounds,'attribution':NOTICE,'items':list(entries.values())})

for name,title,variant in variants:
 params={**common,**variant};entry_id=f'z{args.zoom}-{name}';filename=entry_id+'.png';entries.pop(entry_id,None);publish_catalog();mosaic=Image.new('RGBA',(256*args.span,256*args.span));metrics=[]
 try:
  # Order 2x2 groups so all siblings are warm hits. A single foreground worker
  # protects the CPU/GPU queue and keeps measurements easy to interpret.
  for by in range(0,args.span,2):
   for bx in range(0,args.span,2):
    for dy in range(2):
     for dx in range(2):
      im,m=request(x+bx+dx,y+by+dy,params);mosaic.paste(im,((bx+dx)*256,(by+dy)*256));metrics.append(m)
  if mosaic.getchannel('A').getextrema()[1]==0:raise RuntimeError('empty mosaic')
  target=out/filename;tmp=out/(filename+'.tmp');mosaic.save(tmp,format='PNG');tmp.replace(target)
  result={'name':name,'title':title,'params':params,'tiles':metrics,'success':True,'file':filename};results.append(result)
  entries[entry_id]={'id':entry_id,'title':title,'file':filename,'width':mosaic.width,'height':mosaic.height,'sha256':sha(target),'backend':metrics[0]['backend'],'terrain':metrics[0]['terrain'],'params':dict(params,zoom=args.zoom,lon=args.lon,lat=args.lat),'available':True,'scene_sha256':manifest.get('files',{}).get('config.json',{}).get('sha256'),'renderer_version':caps.get('version'),'source_attribution':NOTICE}
  publish_catalog()
  print('PASS',name,round(sum(m['ms'] for m in metrics),1),metrics[0]['backend'],flush=True)
 except Exception as e:
  results.append({'name':name,'title':title,'params':params,'tiles':metrics,'success':False,'error':str(e)})
  print('FAIL',name,e,flush=True)
 (out/'gallery-metrics.json').write_text(json.dumps({'source':'Synthetic renderer, real regional OSM and Copernicus GLO-30 DSM; not satellite observations','source_sha256':source_sha,'bbox':bounds,'attribution':NOTICE,'capabilities':caps,'z':args.zoom,'start_xy':[x,y],'span':args.span,'variants':results},ensure_ascii=False,indent=2),encoding='utf-8')
# Contact sheets do not alter any individual rendered PNG. Include clear source attribution.
fontpath='/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf'
try:font=ImageFont.truetype(fontpath,19);small=ImageFont.truetype(fontpath,13)
except OSError:font=ImageFont.load_default();small=font
good=[r for r in results if r['success']]
for existing in list(entries):
 if existing.startswith(f'z{args.zoom}-gallery-sheet-'):entries.pop(existing)
for k in range(0,len(good),6):
 group=good[k:k+6];w=500;h=550;sheet=Image.new('RGB',(3*w,((len(group)+2)//3)*h+42),(25,28,33));d=ImageDraw.Draw(sheet)
 for i,r in enumerate(group):
  px=(i%3)*w;py=(i//3)*h;im=Image.open(out/r['file']).convert('RGB');im.thumbnail((w-16,w-16))
  sheet.paste(im,(px+(w-im.width)//2,py+5));d.text((px+10,py+w),r['title'],font=font,fill='white')
  d.text((px+10,py+w+26),r['tiles'][0]['backend'] or 'backend unknown',font=small,fill=(180,190,195))
 d.text((10,sheet.height-35),'SYNTHETIC SCENE | OpenStreetMap contributors (ODbL) | Copernicus WorldDEM-30 (EU/ESA) | See ATTRIBUTION.txt',font=small,fill=(220,220,220))
 sheet_id=f'z{args.zoom}-gallery-sheet-{k//6+1}';path=out/(sheet_id+'.png');tmp=out/(sheet_id+'.png.tmp');sheet.save(tmp,format='PNG');tmp.replace(path)
 entries[sheet_id]={'id':sheet_id,'title':f'Comparison sheet {k//6+1}','file':path.name,'width':sheet.width,'height':sheet.height,'sha256':sha(path),'backend':'comparison','terrain':'dem','params':{'zoom':args.zoom,'comparison':True},'available':True}

publish_catalog()
if any(not r['success'] for r in results): raise SystemExit('One or more variants failed; see gallery-metrics.json (partial gallery retained).')
