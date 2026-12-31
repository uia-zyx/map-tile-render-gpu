"""Render a comparison gallery from actual local RustMap HTTP PNGs.
No imagery synthesis outside the renderer; only assemble returned XYZ tiles.
Usage: python gallery.py http://127.0.0.1:8082 /tmp/monaco-gallery [--span 2]
"""
import argparse, io, json, math, time, urllib.parse, urllib.request, hashlib
from pathlib import Path
from PIL import Image,ImageDraw,ImageFont
p=argparse.ArgumentParser();p.add_argument('base');p.add_argument('out');p.add_argument('--span',type=int,choices=[2,4],default=2);p.add_argument('--prefix',default='');p.add_argument('--zoom',type=int,default=17);p.add_argument('--lon',type=float,default=7.4293);p.add_argument('--lat',type=float,default=43.738);p.add_argument('--dem',default='registry:monaco-copdem');p.add_argument('--variants',help='Comma-separated variant IDs, default: all');args=p.parse_args()
out=Path(args.out);out.mkdir(parents=True,exist_ok=True)
def tile(lon,lat,z):
 n=2**z
 return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
x,y=tile(args.lon,args.lat,args.zoom);x=(x//2)*2;y=(y//2)*2
if args.span==4:x-=2;y-=2
# The examples intentionally share camera/geography within each comparison.
common=dict(azimuth=135,fallback_height=10,dem=args.dem,lighting='day',sensor='none',gsd_cm=100,blur=0,haze=0,noise=0,noise_kind=0)
variants=[
 ('01-3d-day','3D render - day',dict(tilt=45)),
 ('02-3d-night','3D render - night',dict(tilt=45,lighting='night')),
 ('03-orthogonal','Nadir - no optical effects',dict(tilt=0)),
 ('04-optical-fine','Color optics - 0.1 m/px',dict(tilt=0,sensor='optical',gsd_cm=10,blur=1,haze=5,noise=2,noise_kind=2)),
 ('05-optical-07','Color optics - 0.7 m/px',dict(tilt=0,sensor='optical',gsd_cm=70,blur=2,haze=8,noise=3,noise_kind=2)),
 ('06-optical-143','Color optics - 0.7 px/m',dict(tilt=0,sensor='optical',gsd_cm=143,blur=2,haze=10,noise=4,noise_kind=1)),
 ('07-pan','Panchromatic - 1 m/px',dict(tilt=0,sensor='pan',gsd_cm=100,blur=1,haze=4,noise=4,noise_kind=1)),
 ('08-pan-coarse','Panchromatic - 0.1 px/m',dict(tilt=0,sensor='pan',gsd_cm=1000,blur=4,haze=10,noise=10,noise_kind=3)),
 ('09-haze','Color optics - haze and shot noise',dict(tilt=0,sensor='optical',gsd_cm=143,blur=3,haze=35,noise=8,noise_kind=2)),
 ('10-pixel','Pixel art - 2 m/px',dict(tilt=30,sensor='pixel',gsd_cm=200,blur=0,haze=0,noise=0,noise_kind=0)),
 ('11-relief','Terrain - 60 degrees',dict(tilt=60)),
 ('12-night-optical','Night optics - grain',dict(tilt=30,sensor='optical',lighting='night',gsd_cm=100,blur=2,haze=5,noise=7,noise_kind=1))]
if args.variants:
 selected=set(args.variants.split(','));unknown=selected-{v[0] for v in variants}
 if unknown: p.error('Unknown variants '+', '.join(sorted(unknown)))
 variants=[v for v in variants if v[0] in selected]
with urllib.request.urlopen(args.base.rstrip('/')+'/tiles3d/capabilities',timeout=30) as resp:
 caps=json.load(resp)
if not caps.get('enabled') or not caps.get('sensor',{}).get('synthetic'):
 raise SystemExit('Current runtime does not expose experimental 3D/synthetic sensor capability.')
NOTICE='© OpenStreetMap contributors (ODbL 1.0), https://www.openstreetmap.org/copyright. Produced using Copernicus WorldDEM-30 © DLR e.V. 2010-2014 and © Airbus Defence and Space GmbH 2014-2018 provided under COPERNICUS by the European Union and ESA; all rights reserved. The organisations in charge of the Copernicus programme by law or by delegation do not incur any liability for any use of the Copernicus WorldDEM-30.'
(out/'ATTRIBUTION.txt').write_text('Synthetic scene render, not satellite observations.\n'+NOTICE+'\n',encoding='utf-8')
def request(xx,yy,params):
 url=args.base.rstrip('/')+args.prefix+f'/tiles3d/{args.zoom}/{xx}/{yy}.png?'+urllib.parse.urlencode(params)
 start=time.perf_counter()
 with urllib.request.urlopen(url,timeout=180) as r:
  data=r.read(8*1024*1024+1);header={k.lower():v for k,v in r.headers.items()}
  if len(data)>8*1024*1024 or not data.startswith(b'\x89PNG\r\n\x1a\n'):raise RuntimeError('invalid PNG response')
  if header.get('x-map-3d-terrain')!='dem':raise RuntimeError('real DEM not confirmed by server')
  if not header.get('x-map-3d-backend'):raise RuntimeError('3D backend not confirmed by server')
  if params['sensor']!='none' and header.get('x-map-imagery')!='synthetic-scene-not-satellite':raise RuntimeError('synthetic camera mode not confirmed')
 im=Image.open(io.BytesIO(data)).convert('RGBA')
 if im.size!=(256,256):raise RuntimeError(('invalid tile dimensions',im.size))
 return im,{'x':xx,'y':yy,'ms':(time.perf_counter()-start)*1000,'backend':header.get('x-map-3d-backend'),'cache':header.get('x-map-3d-cache'),'terrain':header.get('x-map-3d-terrain'),'sensor':header.get('x-map-imagery'),'sha256':hashlib.sha256(data).hexdigest()}
results=[]
for name,title,variant in variants:
 params={**common,**variant};mosaic=Image.new('RGBA',(256*args.span,256*args.span));metrics=[]
 try:
  # Order 2x2 groups so all siblings are warm hits. A single foreground worker
  # protects the CPU/GPU queue and keeps measurements easy to interpret.
  for by in range(0,args.span,2):
   for bx in range(0,args.span,2):
    for dy in range(2):
     for dx in range(2):
      im,m=request(x+bx+dx,y+by+dy,params);mosaic.paste(im,((bx+dx)*256,(by+dy)*256));metrics.append(m)
  mosaic.save(out/(name+'.png'))
  if mosaic.getchannel('A').getextrema()[1]==0:raise RuntimeError('empty mosaic')
  results.append({'name':name,'title':title,'params':params,'tiles':metrics,'success':True})
  print('PASS',name,round(sum(m['ms'] for m in metrics),1),metrics[0]['backend'],flush=True)
 except Exception as e:
  results.append({'name':name,'title':title,'params':params,'tiles':metrics,'success':False,'error':str(e)})
  print('FAIL',name,e,flush=True)
 (out/'gallery-metrics.json').write_text(json.dumps({'source':'Synthetic renderer, real OSM Monaco and Copernicus GLO-30 DSM; not satellite observations','attribution':NOTICE,'capabilities':caps,'z':args.zoom,'start_xy':[x,y],'span':args.span,'variants':results},ensure_ascii=False,indent=2),encoding='utf-8')
# Contact sheets do not alter any individual rendered PNG. Include clear source attribution.
fontpath='/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf'
try:font=ImageFont.truetype(fontpath,19);small=ImageFont.truetype(fontpath,13)
except OSError:font=ImageFont.load_default();small=font
good=[r for r in results if r['success']]
for k in range(0,len(good),6):
 group=good[k:k+6];w=500;h=550;sheet=Image.new('RGB',(3*w,((len(group)+2)//3)*h+42),(25,28,33));d=ImageDraw.Draw(sheet)
 for i,r in enumerate(group):
  px=(i%3)*w;py=(i//3)*h;im=Image.open(out/(r['name']+'.png')).convert('RGB');im.thumbnail((w-16,w-16))
  sheet.paste(im,(px+(w-im.width)//2,py+5));d.text((px+10,py+w),r['title'],font=font,fill='white')
  d.text((px+10,py+w+26),r['tiles'][0]['backend'] or 'backend unknown',font=small,fill=(180,190,195))
 d.text((10,sheet.height-35),'SYNTHETIC SCENE | OpenStreetMap contributors (ODbL) | Copernicus WorldDEM-30 (EU/ESA) | See ATTRIBUTION.txt',font=small,fill=(220,220,220))
 sheet.save(out/f'gallery-sheet-{k//6+1}.png')

if any(not r['success'] for r in results): raise SystemExit('One or more variants failed; see gallery-metrics.json (partial gallery retained).')
