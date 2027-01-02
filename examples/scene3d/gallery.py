"""Render a comparison gallery from actual local RustMap HTTP PNGs.
No imagery synthesis outside the renderer; only assemble returned XYZ tiles.
Usage: python gallery.py http://127.0.0.1:8082 /tmp/monaco-gallery [--span 2]
"""
import argparse, io, json, math, time, urllib.parse, urllib.request, urllib.error, hashlib, re
from pathlib import Path
from regional_sources import atomic_json,sha,checked_bbox
from scene_catalog import catalog as scene_catalog,profiles
from gallery_contract import capability_issue,validate_variant_response,summarize_relief
from PIL import Image,ImageDraw,ImageFont
p=argparse.ArgumentParser();p.add_argument('base');p.add_argument('out');p.add_argument('--span',type=int,choices=[2,4],default=2);p.add_argument('--prefix',default='');p.add_argument('--project-style',choices=[x['id'] for x in profiles()]);p.add_argument('--include-raytrace',action='store_true',help='Opt in to additional experimental CPU-BVH PNG presets');p.add_argument('--zoom',type=int);p.add_argument('--lon',type=float);p.add_argument('--lat',type=float);p.add_argument('--dem',default='registry:region-copdem');p.add_argument('--manifest',type=Path);p.add_argument('--imagery-layer',help='Optional saved GeoTIFF layer id or auto for manifest-owned hybrid comparisons');p.add_argument('--allow-partial-imagery',action='store_true',help='Permit hybrid mosaic window extending outside the declared imagery footprint; record limitation');p.add_argument('--variants',help='Comma-separated variant IDs, default: six photographic presets');args=p.parse_args()
if args.project_style and args.prefix:p.error('--project-style and --prefix are mutually exclusive')
if args.project_style:args.prefix='/api/projects/'+args.project_style
if args.prefix and not re.fullmatch(r'/api/projects/[A-Za-z0-9_-]{1,80}',args.prefix):p.error('Invalid project API prefix')
out=Path(args.out).resolve();out.mkdir(parents=True,exist_ok=True)
if any(x.is_symlink() for x in out.iterdir()):raise SystemExit('Refusing symlinked gallery output')
candidates=[args.manifest] if args.manifest else [out.parent/'manifest.json',Path(__file__).resolve().parent/'work'/'manifest.json']
manifest_path=next((x for x in candidates if x.is_file()),None)
if manifest_path is None:raise SystemExit('Provide the prepared regional fixture --manifest work/manifest.json')
manifest=json.loads(manifest_path.read_text(encoding='utf-8'));bounds=checked_bbox(manifest['bbox']);source_sha=manifest['source']['osm']['sha256'];camera=manifest['camera']
image_record=manifest.get('source',{}).get('imagery')
if args.imagery_layer=='auto':args.imagery_layer=image_record.get('layer_id') if image_record else None
if args.imagery_layer and (not image_record or image_record.get('layer_id')!=args.imagery_layer):p.error('Imagery layer must be explicitly recorded in this prepared fixture manifest')
if args.imagery_layer and image_record.get('overlap_bbox'):
 w,s,e,n=image_record['overlap_bbox'];default_camera={'lon':(w+e)/2,'lat':(s+n)/2}
else:default_camera=camera
if args.lon is None:args.lon=default_camera['lon']
if args.lat is None:args.lat=default_camera['lat']
if not (bounds[0]<args.lon<bounds[2] and bounds[1]<args.lat<bounds[3]):p.error('Camera must be within prepared regional bbox')
rows=scene_catalog(args.imagery_layer)['items'];by_id={row['id']:row for row in rows}
explicit=set(args.variants.split(',')) if args.variants else None
if explicit and explicit-set(by_id):p.error('Unknown variants '+', '.join(sorted(explicit-set(by_id))))
def tile(lon,lat,z):
 n=2**z
 return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
def tile_window(z):
 xx,yy=tile(args.lon,args.lat,z);xx=(xx//2)*2;yy=(yy//2)*2
 if args.span==4:xx-=2;yy-=2
 lon_at=lambda a:a/(2**z)*360-180
 lat_at=lambda a:math.degrees(math.atan(math.sinh(math.pi*(1-2*a/(2**z)))))
 return xx,yy,[lon_at(xx),lat_at(yy+args.span),lon_at(xx+args.span),lat_at(yy)]
def within(inner,outer):return all((inner[0]>=outer[0]-1e-8,inner[1]>=outer[1]-1e-8,inner[2]<=outer[2]+1e-8,inner[3]<=outer[3]+1e-8))
if args.zoom is None:
 args.zoom=max(18,camera['zoom']) if source_sha=='9f15a769c9d95ca453044715339aa6b60498ac6715c2df13e8f0036840b47249' else camera['zoom']
 if explicit:
  recommended={by_id[id]['recommended_zoom'] for id in explicit if 'recommended_zoom' in by_id[id]}
  if len(recommended)>1:p.error('Selected specialized presets recommend different zooms; use separate --zoom requests')
  if recommended:
   suggested=recommended.pop()
   if suggested<=13 and not within(tile_window(suggested)[2],bounds):
    print(f'Overview z{suggested} is larger than prepared PBF/DEM coverage; using regional zoom z{args.zoom}. Choose a larger region for the overview.',flush=True)
   else:args.zoom=suggested
if not 1<=args.zoom<=22 or not (bounds[0]<args.lon<bounds[2] and bounds[1]<args.lat<bounds[3]):p.error('Camera must be within prepared regional bbox; zoom 1..22')
x,y,window_bbox=tile_window(args.zoom)
if min(x,y)<0 or max(x,y)+args.span>2**args.zoom:p.error('Mosaic crosses XYZ world bounds; change camera or zoom')
# The examples intentionally share camera/geography within each comparison.
common=dict(gsd_latitude=args.lat,azimuth=135,fallback_height=10,dem=args.dem,lighting='day',sensor='none',gsd_cm=100,blur=0,haze=0,noise=0,noise_kind=0,motion=0,motion_angle=0)
if explicit:
 for id in explicit:
  row=by_id[id]
  if row['mode']=='live':p.error(f'{id} is a Live 3D camera preset, not a native PNG variant')
  if not row['available']:p.error(f'{id} requires prepared local imagery and --imagery-layer auto')
selected=[row for row in rows if row['mode']!='live' and row['available'] and (row['id'] in explicit if explicit else row.get('primary_photo',False) or args.include_raytrace and row['experimental'] and not row.get('gallery_opt_in',False))]
with urllib.request.urlopen(args.base.rstrip('/')+'/tiles3d/capabilities',timeout=30) as resp:caps=json.load(resp)
if not caps.get('enabled') or not caps.get('sensor',{}).get('synthetic'):raise SystemExit('Current runtime does not expose experimental 3D/synthetic sensor capability.')
project_revision=None
if args.prefix:
 with urllib.request.urlopen(args.base.rstrip('/')+args.prefix,timeout=30) as resp:project=json.load(resp)
 project_revision=project.get('revision')
 if not project_revision or project.get('applied') is not True:raise SystemExit('Saved project revision unavailable; cannot label this gallery as a project style')
variants=[];skipped=[]
for row in selected:
 issue=capability_issue(row,caps,args.zoom)
 if not issue and 'cloud_type' in row['params'] and args.zoom<=13 and not within(window_bbox,bounds):issue='overview mosaic extends beyond prepared PBF/DEM extent; choose a larger region or higher zoom'
 if issue:
  if explicit or (row['experimental'] and args.include_raytrace and not (caps.get('raytrace') or {}).get('available')):p.error(row['id']+': '+issue)
  skipped.append({'id':row['id'],'reason':issue});print('SKIP',row['id'],issue,flush=True);continue
 variants.append((row['id'],row['title'],row['params']))
if not variants:p.error('No supported native PNG variants selected')
uses_imagery=any(v[2].get('imagery') for v in variants)
partial_imagery=False
if uses_imagery:
 coverage=image_record.get('footprint_bbox');issue=None
 if not coverage:issue='imagery spatial coverage metadata missing; rerun prepare.py with the existing licensed imagery'
 else:
  iw,isouth,ie,inorth=checked_bbox(coverage);mw,ms,me,mn=window_bbox
  if max(iw,mw)>=min(ie,me) or max(isouth,ms)>=min(inorth,mn):issue='hybrid mosaic is outside actual georeferenced imagery footprint'
  partial_imagery=(mw<iw-1e-8 or ms<isouth-1e-8 or me>ie+1e-8 or mn>inorth+1e-8)
  if not issue and partial_imagery and not args.allow_partial_imagery:issue='hybrid mosaic extends outside imagery footprint; choose covered camera/span or --allow-partial-imagery'
 if issue:
  if explicit:p.error(issue)
  # The default local gallery should still complete its synthetic variants
  # even when an optional small imagery upload does not cover this mosaic.
  for v in variants:
   if v[2].get('imagery'):skipped.append({'id':v[0],'reason':issue});print('SKIP',v[0],issue,flush=True)
  variants=[v for v in variants if not v[2].get('imagery')];uses_imagery=False;partial_imagery=False
  if not variants:p.error('No supported native PNG variants selected')
NOTICE='© OpenStreetMap contributors (ODbL 1.0), https://www.openstreetmap.org/copyright. Produced using Copernicus WorldDEM-30 © DLR e.V. 2010-2014 and © Airbus Defence and Space GmbH 2014-2018 provided under COPERNICUS by the European Union and ESA; all rights reserved. The organisations in charge of the Copernicus programme by law or by delegation do not incur any liability for any use of the Copernicus WorldDEM-30.'
BASE_NOTICE=NOTICE
if image_record:NOTICE+=' | '+image_record['attribution']
scene_sha=manifest.get('files',{}).get('config.json',{}).get('sha256');dem_sha=manifest.get('files',{}).get('data/dem-native.tif',{}).get('sha256');img_sha=image_record.get('sha256') if image_record else None
identity={'scene':scene_sha,'dem':dem_sha,'imagery':img_sha,'asset_registry':manifest.get('asset_registry'),'source':source_sha,'bbox':bounds,'zoom':args.zoom,'start_xy':[x,y],'span':args.span,'camera':[args.lon,args.lat],'dem_selector':args.dem,'backend':caps.get('renderer'),'renderer_version':caps.get('version'),'project':args.prefix or 'configured-root','project_revision':project_revision}
def digest(value):return hashlib.sha256(json.dumps(value,sort_keys=True,separators=(',',':'),ensure_ascii=False).encode()).hexdigest()[:12]
run_key=digest(identity)
(out/'ATTRIBUTION.txt').write_text('Synthetic and optional georeferenced-input hybrid scene renders; not original satellite observations.\n'+NOTICE+'\n',encoding='utf-8')
def request(xx,yy,params,row):
 url=args.base.rstrip('/')+args.prefix+f'/tiles3d/{args.zoom}/{xx}/{yy}.png?'+urllib.parse.urlencode(params)
 start=time.perf_counter()
 try: response=urllib.request.urlopen(url,timeout=180)
 except urllib.error.HTTPError as e:raise RuntimeError(f'HTTP {e.code}: '+e.read(1024).decode('utf-8','replace')) from e
 with response as r:
  data=r.read(8*1024*1024+1);header={k.lower():v for k,v in r.headers.items()}
  if len(data)>8*1024*1024 or not data.startswith(b'\x89PNG\r\n\x1a\n'):raise RuntimeError('invalid PNG response')
  if header.get('x-map-3d-terrain')!='dem':raise RuntimeError('real DEM not confirmed by server')
  grounding=manifest.get('terrain_grounding',{})
  if grounding and (header.get('x-map-3d-terrain-surface')!=grounding.get('surface_kind') or header.get('x-map-3d-terrain-grounding')!=grounding.get('grounding_mode')):raise RuntimeError('Native DEM/DSM grounding does not match prepared fixture declaration')
  if not header.get('x-map-3d-backend'):raise RuntimeError('3D backend not confirmed by server')
  proof=validate_variant_response(row,params,header,args.zoom)
  if params.get('imagery'):
   wanted='georeferenced-raster-drape-with-simulated-sensor' if params['sensor']!='none' else 'georeferenced-raster-drape'
   if header.get('x-map-imagery')!=wanted:raise RuntimeError('real imagery drape not confirmed')
  elif params['sensor']!='none' and header.get('x-map-imagery')!='synthetic-scene-not-satellite':raise RuntimeError('synthetic camera mode not confirmed')
 im=Image.open(io.BytesIO(data)).convert('RGBA')
 if im.size!=(256,256):raise RuntimeError(('invalid tile dimensions',im.size))
 return im,{'x':xx,'y':yy,'ms':(time.perf_counter()-start)*1000,'backend':header.get('x-map-3d-backend'),**proof,'material_profile':header.get('x-map-3d-material-profile'),'cache':header.get('x-map-3d-cache'),'terrain':header.get('x-map-3d-terrain'),'terrain_surface':header.get('x-map-3d-terrain-surface'),'terrain_grounding':header.get('x-map-3d-terrain-grounding'),'sensor':header.get('x-map-imagery'),'aa_samples':header.get('x-map-3d-aa-samples'),'detail_profile':header.get('x-map-3d-detail-profile'),'effective_projected_gsd_m':header.get('x-map-3d-gsd-effective-projected-m'),'effective_ground_gsd_m':header.get('x-map-3d-gsd-effective-ground-m'),'source_ground_gsd_m':header.get('x-map-3d-gsd-source-ground-m'),'gsd_limit':header.get('x-map-3d-gsd-limit'),'sha256':hashlib.sha256(data).hexdigest()}
results=[]
catalog_path=out/'catalog.json';entries={}
if catalog_path.exists():
 previous=json.loads(catalog_path.read_text(encoding='utf-8'))
 if previous.get('source_sha256')!=source_sha or previous.get('bbox')!=bounds:
  raise SystemExit('Gallery belongs to another regional fixture; choose a fresh output directory')
 for item in previous.get('items',[]):
  file=item.get('file','')
  if not re.fullmatch(r'[A-Za-z0-9_-][A-Za-z0-9._-]{0,123}\.png',file) or '..' in file:continue
  path=out/file
  if path.parent==out and path.is_file() and not path.is_symlink() and sha(path)==item.get('sha256'):entries[item['id']]=item

def publish_catalog():
 catalog={'version':1,'synthetic':True,'source_sha256':source_sha,'bbox':bounds,'attribution':NOTICE,'items':list(entries.values())}
 if len(entries)>256 or len(json.dumps(catalog,ensure_ascii=False,indent=2).encode())>512*1024:raise RuntimeError('Editor gallery exceeds 256 entries / 512 KiB. Choose a new output directory; no existing PNGs deleted.')
 atomic_json(catalog_path,catalog)
planned={f'z{args.zoom}-{v[0]}-{digest(dict(identity,params=dict(common,**v[2])))}' for v in variants}
if len(set(entries)|planned)+math.ceil(len(variants)/6)>256:p.error('Editor gallery cap (256 entries) would be exceeded; choose a fresh output directory')

for name,title,variant in variants:
 params={**common,**variant};entry_id=f'z{args.zoom}-{name}-{digest(dict(identity,params=params))}';filename=entry_id+'.png';entries.pop(entry_id,None);publish_catalog();mosaic=Image.new('RGBA',(256*args.span,256*args.span));metrics=[]
 try:
  # Order 2x2 groups so all siblings are warm hits. A single foreground worker
  # protects the CPU/GPU queue and keeps measurements easy to interpret.
  for by in range(0,args.span,2):
   for bx in range(0,args.span,2):
    for dy in range(2):
     for dx in range(2):
      im,m=request(x+bx+dx,y+by+dy,params,by_id[name]);mosaic.paste(im,((bx+dx)*256,(by+dy)*256));metrics.append(m)
  if mosaic.getchannel('A').getextrema()[1]==0:raise RuntimeError('empty mosaic')
  relief_summary=None
  if params.get('geometry_relief_cm'):
   relief_summary=summarize_relief([v['geometry_relief'] for v in metrics])
   if relief_summary['status']=='no-eligible-roof-in-rendered-tiles':raise RuntimeError('No eligible source-height roof in rendered tiles; choose a close-up camera containing a qualifying roof')
   if relief_summary['status']=='cached-counts-unavailable':title+=' (cached mesh counts unavailable)'
   else:title+=' (changed geometry confirmed)'
  target=out/filename;tmp=out/(filename+'.tmp');mosaic.save(tmp,format='PNG');tmp.replace(target)
  result={'name':name,'title':title,'params':params,'tiles':metrics,'success':True,'file':filename,'geometry_relief_summary':relief_summary,'raytrace_volume_capability':(caps.get('raytrace') or {}).get('volume_atmosphere') if params.get('renderer')=='raytrace' and params.get('weather') in ('cloudy','fog','rain','snow') else None};results.append(result)
  entries[entry_id]={'id':entry_id,'title':title,'file':filename,'width':mosaic.width,'height':mosaic.height,'sha256':sha(target),'backend':metrics[0]['backend'],'terrain':metrics[0]['terrain'],'terrain_surface':metrics[0].get('terrain_surface'),'terrain_grounding':metrics[0].get('terrain_grounding'),'cloud_type':metrics[0].get('cloud_type'),'material_profile':metrics[0].get('material_profile'),'raytrace_volume_capability':(caps.get('raytrace') or {}).get('volume_atmosphere') if params.get('renderer')=='raytrace' and params.get('weather') in ('cloudy','fog','rain','snow') else None,'geometry_relief_summary':relief_summary,'params':dict(params,zoom=args.zoom,lon=args.lon,lat=args.lat),'available':True,'scene_sha256':scene_sha,'renderer_version':caps.get('version'),'project_style':args.project_style,'project_revision':project_revision,'source_attribution':NOTICE if params.get('imagery') else BASE_NOTICE,'variant':name,'run_key':run_key,'input_imagery_kind':image_record.get('operator_declared_kind','unknown') if params.get('imagery') else None,'imagery_footprint_partial':partial_imagery if params.get('imagery') else None,'window_bbox':window_bbox}
  publish_catalog()
  print('PASS',name,round(sum(m['ms'] for m in metrics),1),metrics[0]['backend'],flush=True)
 except Exception as e:
  results.append({'name':name,'title':title,'params':params,'tiles':metrics,'success':False,'error':str(e)})
  print('FAIL',name,e,flush=True)
 metrics_document={'source':'Generated 3D scene, real OSM and Copernicus GLO-30 DSM; optional operator georeferenced imagery; never an original satellite observation','source_sha256':source_sha,'bbox':bounds,'attribution':NOTICE,'capabilities':caps,'z':args.zoom,'start_xy':[x,y],'span':args.span,'window_bbox':window_bbox,'run_key':run_key,'scene_sha256':scene_sha,'dem_sha256':dem_sha,'imagery_sha256':img_sha,'imagery_footprint_partial':partial_imagery if uses_imagery else None,'project_style':args.project_style,'project_revision':project_revision,'skipped_unsupported':skipped,'variants':results}
 atomic_json(out/f'gallery-metrics-{run_key}.json',metrics_document);atomic_json(out/'gallery-metrics.json',metrics_document)
# Contact sheets do not alter any individual rendered PNG. Include clear source attribution.
fontpath='/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf'
try:font=ImageFont.truetype(fontpath,19);small=ImageFont.truetype(fontpath,13)
except OSError:font=ImageFont.load_default();small=font
good=[r for r in results if r['success']]
sheet_key=digest({'run':run_key,'variants':[r['name'] for r in good]})
for k in range(0,len(good),6):
 group=good[k:k+6];w=500;h=550;sheet=Image.new('RGB',(3*w,((len(group)+2)//3)*h+42),(25,28,33));d=ImageDraw.Draw(sheet)
 for i,r in enumerate(group):
  px=(i%3)*w;py=(i//3)*h;im=Image.open(out/r['file']).convert('RGB');im.thumbnail((w-16,w-16))
  sheet.paste(im,(px+(w-im.width)//2,py+5));d.text((px+10,py+w),r['title'][:54],font=font,fill='white')
  m=r['tiles'][0];label=m['backend'] or 'backend unknown'
  if m.get('effective_ground_gsd_m'):label+=f' | GSD {m["effective_ground_gsd_m"]} m'
  if r['params'].get('imagery'):label+=' | hybrid'
  d.text((px+10,py+w+26),label[:72],font=small,fill=(180,190,195))
 d.text((10,sheet.height-35),'GENERATED SCENE / HYBRID | OpenStreetMap contributors (ODbL) | Copernicus WorldDEM-30 (EU/ESA) | See ATTRIBUTION.txt',font=small,fill=(220,220,220))
 sheet_id=f'z{args.zoom}-gallery-sheet-{k//6+1}-{sheet_key}';path=out/(sheet_id+'.png');tmp=out/(sheet_id+'.png.tmp');sheet.save(tmp,format='PNG');tmp.replace(path)
 entries[sheet_id]={'id':sheet_id,'title':f'Comparison sheet {k//6+1}','file':path.name,'width':sheet.width,'height':sheet.height,'sha256':sha(path),'backend':'comparison','terrain':'dem','params':{'zoom':args.zoom,'comparison':True},'available':True,'run_key':run_key,'source_attribution':NOTICE}

publish_catalog()
if any(not r['success'] for r in results): raise SystemExit('One or more variants failed; see gallery-metrics.json (partial gallery retained).')
