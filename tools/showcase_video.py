#!/usr/bin/env python3
"""Build a silent showcase from actual raster/browser captures; never downloads or invents images.
Requires Python 3.10+, Pillow, ffmpeg and ffprobe. Source inputs intentionally not committed.
"""
from __future__ import annotations
import argparse, hashlib, json, math, os, shutil, subprocess, tempfile
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont, ImageOps

W,H=1920,1080
BG=(16,21,29); CARD=(31,39,50); BORDER=(70,86,105); WHITE=(237,244,251); MUTED=(166,183,203); ACCENT=(134,201,255)
FONT_ROOT=Path('/usr/share/fonts/truetype/dejavu')
PAGES=10

def font(size:int,bold:bool=False):
 return ImageFont.truetype(str(FONT_ROOT / ('DejaVuSans-Bold.ttf' if bold else 'DejaVuSans.ttf')),size)

def sha(path:Path): return hashlib.sha256(path.read_bytes()).hexdigest()
def text(d,xy,s,size=28,color=WHITE,bold=False): d.text(xy,s,font=font(size,bold),fill=color)
def wrap(d,xy,s,max_width,size=28,color=MUTED,bold=False,leading=1.35):
 f=font(size,bold);x,y=xy;line=''
 for paragraph in s.split('\n'):
  for word in paragraph.split():
   nxt=f'{line} {word}'.strip()
   if d.textlength(nxt,font=f)>max_width and line:
    d.text((x,y),line,font=f,fill=color);y+=round(size*leading);line=word
   else:line=nxt
  if line:d.text((x,y),line,font=f,fill=color);y+=round(size*leading);line=''
 return y

def backdrop(page,section,title,subtitle):
 im=Image.new('RGB',(W,H),BG);d=ImageDraw.Draw(im)
 # Quiet blue-gray gradient, unobtrusive edge detail. No invented geographic content.
 for y in range(H):
  t=y/H;d.line((0,y,W,y),fill=(int(23-8*t),int(31-10*t),int(43-14*t)))
 for x in range(96,W,80):d.line((x,0,x,H),fill=(28,36,47),width=1)
 d.rounded_rectangle((36,30,W-36,H-30),radius=30,outline=(53,67,84),width=2)
 d.rounded_rectangle((70,58,115,103),radius=12,fill=(39,61,83),outline=(92,150,198),width=2)
 # Simple original layered-map mark.
 for y in (70,79,88):d.line([(81,y),(93,y-5),(104,y),(93,y+5),(81,y)],fill=ACCENT,width=2)
 text(d,(130,65),'RUSTMAP STUDIO',24,ACCENT,True);text(d,(1470,65),section.upper(),24,MUTED,True)
 text(d,(72,128),title,62,WHITE,True);wrap(d,(76,206),subtitle,1760,28,MUTED)
 d.line((72,984,W-72,984),fill=BORDER,width=1)
 text(d,(74,1009),'Actual captures  •  © OpenStreetMap contributors  /  Copernicus DEM  /  IGN BD ORTHO  /  Poly Haven CC0 assets',20,MUTED)
 text(d,(1684,1006),f'{page+1:02d} / {PAGES:02d}',22,ACCENT,True)
 return im,d

def panel(im,d,src,box,label,detail=''):
 x,y,w,h=box;d.rounded_rectangle((x,y,x+w,y+h),radius=22,fill=CARD,outline=BORDER,width=2)
 # Keep complete native captures (no crop, no relighting or map fabrication).
 content_h=h-95;original=src.convert('RGB');pic=ImageOps.contain(original,(w-28,content_h-16),Image.Resampling.LANCZOS)
 dx=x+(w-pic.width)//2;dy=y+14+(content_h-16-pic.height)//2
 im.paste(pic,(dx,dy));d.line((x+15,y+content_h,x+w-15,y+content_h),fill=BORDER,width=1)
 text(d,(x+19,y+content_h+10),label,27,WHITE,True)
 if detail:wrap(d,(x+19,y+content_h+47),detail,w-38,19,MUTED,leading=1.18)

def instruction(d,x,y,number,title,body,width=515):
 d.rounded_rectangle((x,y,x+51,y+51),radius=12,fill=(35,62,90),outline=(84,140,188),width=2)
 text(d,(x+11,y+10),number,25,ACCENT,True);text(d,(x+66,y),title,31,WHITE,True)
 wrap(d,(x+66,y+44),body,width-66,23,MUTED,leading=1.26)

def make_cards(s,cloud_evidence,cloud_panels=None,extra_panels=None,extra_title=None,extra_subtitle=None,extra_evidence=None,extra_note=None):
 global PAGES
 PAGES=10+bool(extra_panels)
 cards=[]
 im,d=backdrop(0,'Feature presentation','One map. Multiple renderers.','Independent Rust cartographic engine  ·  browser Studio  ·  server PNG and live geometry')
 panel(im,d,s['solid'],(72,282,835,652),'3D PNG  |  native source geometry','Monaco OSM + approximate Copernicus DSM; generated 3D objects')
 panel(im,d,s['hybrid-rgb'],(928,282,920,652),'Hybrid aerial visualization','Authorized IGN orthophoto input + synthetic 3D scene, not satellite observation')
 cards.append(im)
 im,d=backdrop(1,'2D Studio','Design maps without code.','Project layers, universal styles, native PNG and compatible PBF + JSON; Liquid Glass interface.')
 panel(im,d,s['cartographic'],(72,282,940,652),'Real cartographic map','Monaco OSM / CPU proof; archival UI capture')
 panel(im,d,s['liquid-ui'],(1032,282,816,652),'Liquid Glass Studio','Actual Chromium UI; synthetic interface-test dataset')
 cards.append(im)
 im,d=backdrop(2,'Atlas & delivery','Publish a map, not just tiles.','One server-rendered image, XYZ and single WMS; map sheets, scale, legend, projections and export.')
 panel(im,d,s['atlas'],(72,282,896,652),'Native 1:50,000 sheet','Existing verified 2000 × 2000 sheet; Tula gallery')
 instruction(d,1026,318,'01','Single WMS','One selected extent and output image; server combines layers.',width=810)
 instruction(d,1026,477,'02','Atlas & sheets','Frames, grids, legends and exact map scale where capabilities allow.',width=810)
 instruction(d,1026,650,'03','Vector delivery','MapLibre PBF + JSON, MBTiles export, optional Tegola cache or direct SQL.',width=810)
 cards.append(im)
 im,d=backdrop(3,'Native 3D tiles','Real source terrain, illustrative detail.','3D scene built from source geometry, elevation data and configurable materials, not a tilted map image.')
 panel(im,d,s['solid'],(72,282,872,652),'Source mesh + materials','V12 native 3D PNG · Monaco · DSM approximation')
 panel(im,d,s['relief'],(965,282,883,652),'Terrain relief','V12 native 3D PNG · same geographic fixture')
 cards.append(im)
 im,d=backdrop(4,'Rendering paths','Raster PBR or CPU ray tracing.','Same native server tile, same source and camera. Each rendering path has its own supported effects.')
 panel(im,d,s['raster'],(72,282,872,652),'Raster PBR  |  software Vulkan','V15 native HTTP PNG · z17 · 256 px original')
 panel(im,d,s['raytrace'],(965,282,883,652),'Experimental CPU BVH ray tracing','V15 native HTTP PNG · z17 · 256 px original · no hardware RT or full GI claim')
 cards.append(im)
 im,d=backdrop(5,'Solar lighting','Five times of day. One scene.','Native solar presets move the light and shadows; lighting, materials and exposure are part of the render.')
 names=[('dawn','Dawn'),('day','Day'),('bright','Bright sun'),('sunset','Sunset'),('night','Night')]
 for i,(key,label) in enumerate(names):panel(im,d,s[key],(72+i*356,320,336,505),label,'V15 native PNG')
 text(d,(76,872),'Same Monaco z17 tile · software Vulkan PBR reference proof · actual 256 px captures',23,MUTED)
 cards.append(im)
 im,d=backdrop(6,'Optical styles','Aerial input. Configurable appearance.','Real georeferenced imagery can texture the 3D scene. Optical and monochrome styles simulate a sensor response.')
 panel(im,d,s['hybrid-rgb'],(72,282,872,652),'Hybrid color','V12 native PNG · authorized IGN BD ORTHO input')
 panel(im,d,s['hybrid-mono'],(965,282,883,652),'Hybrid monochrome','Simulated optical response · not original satellite imagery')
 cards.append(im)
 im,d=backdrop(7,'Atmosphere','Clouds and shadows, simulated in 3D.','Cloud volumes and visibility are rendered from scene/lighting parameters. This is a simulation, not observed weather.')
 cloud_panels=cloud_panels or [('cloud-clear','Clear'),('cloud-raster','Raster clouds'),('cloud-raytrace','CPU BVH clouds')]
 pw=(1776-20*(len(cloud_panels)-1))//len(cloud_panels)
 for i,(key,label) in enumerate(cloud_panels):panel(im,d,s[key],(72+i*(pw+20),282,pw,652),label,cloud_evidence)
 cards.append(im)
 if extra_panels:
  im,d=backdrop(len(cards),'Native PNG details',extra_title,extra_subtitle)
  if len(extra_panels)==1:
   key,label=extra_panels[0];panel(im,d,s[key],(72,282,872,652),label,extra_evidence)
   d.rounded_rectangle((965,282,1848,934),radius=22,fill=CARD,outline=BORDER,width=2)
   text(d,(1000,330),'Native renderer verification',36,ACCENT,True)
   end=wrap(d,(1000,405),extra_note or extra_evidence,780,35,WHITE,leading=1.38)
   wrap(d,(1000,max(690,end+40)),'Actual server PNG; source-detail capabilities do not imply a visual improvement at every zoom.',780,24,MUTED,leading=1.3)
  else:
   pw=(1776-20*(len(extra_panels)-1))//len(extra_panels)
   for i,(key,label) in enumerate(extra_panels):panel(im,d,s[key],(72+i*(pw+20),282,pw,652),label,extra_evidence)
  cards.append(im)
 im,d=backdrop(len(cards),'Interactive geometry','Orbit the scene in Live 3D.','GLB mesh geometry rendered in the browser; separate from fixed server 3D PNG tiles.')
 panel(im,d,s['live-native'],(72,282,872,652),'Native source geometry','V12 actual Chromium capture · local scene, approximate effect parity')
 panel(im,d,s['live-hybrid'],(965,282,883,652),'Georeferenced imagery in Live','V12 actual Chromium capture · authorized IGN image input')
 cards.append(im)
 im,d=backdrop(len(cards),'Get started','Build your own project.','Rust  ·  PostGIS  ·  Tegola  ·  GDAL  ·  wgpu  ·  MapLibre GL  ·  React')
 panel(im,d,s['live-cloud'],(72,282,665,652),'Live 3D  |  local cloud volume','V14 actual browser proof; scene-scaled simulated clouds')
 instruction(d,794,295,'05','Editable example projects','Natural · Aerial · Cartographic · Night · Terrain',width=1010)
 instruction(d,794,430,'69','Render presets','Selectable example presets; customize project layers, camera and supported effects.',width=1010)
 instruction(d,794,577,'01','Docker Compose','Prepare regional data once, then start the renderer and Studio. See examples/scene3d.',width=1010)
 d.rounded_rectangle((794,755,1817,922),radius=20,fill=(27,44,62),outline=(81,132,174),width=2)
 text(d,(824,784),'github.com/uia-zyx/rust-map-studio',34,ACCENT,True)
 wrap(d,(826,840),'Source, reproducible examples, and documentation. No claim of physical-GPU performance or photorealistic weather.',955,24,MUTED,leading=1.2)
 cards.append(im)
 return cards

def run(cmd): subprocess.run(cmd,check=True)
def motion(im,t):
 # 1.2% slow push keeps source labels intact in the safe framing margins.
 scale=1+.012*t;cw=W/scale;ch=H/scale;left=(W-cw)/2;top=(H-ch)/2
 return im.transform((W,H),Image.Transform.EXTENT,(left,top,left+cw,top+ch),resample=Image.Resampling.BICUBIC)

def encode(cards,out,seconds=3.8,fps=24):
 n=round(seconds*fps);f=round(.40*fps);args=['ffmpeg','-hide_banner','-loglevel','error','-y','-f','rawvideo','-pix_fmt','rgb24','-s',f'{W}x{H}','-r',str(fps),'-i','-','-an','-c:v','libx264','-preset','veryfast','-crf','21','-threads','3','-pix_fmt','yuv420p','-movflags','+faststart',str(out)]
 proc=subprocess.Popen(args,stdin=subprocess.PIPE)
 try:
  for i,card in enumerate(cards):
   # 12 evenly spaced keyframes preserve gentle movement with bounded CPU work.
   keys=[motion(card,k/11) for k in range(12)]
   for j in range(n):
    frame=keys[min(11,round(j/(n-1)*11))]
    if i+1<len(cards) and j>=n-f:
     a=(j-(n-f)+1)/f;a=a*a*(3-2*a);frame=Image.blend(frame,cards[i+1],a)
    proc.stdin.write(frame.tobytes())
   print(f'encoded slide {i+1}/{len(cards)}',flush=True)
 finally:
  if proc.stdin:proc.stdin.close()
 code=proc.wait()
 if code:raise RuntimeError(f'ffmpeg exited {code}')

def gif(cards,out):
 with tempfile.TemporaryDirectory(prefix='rustmap-preview-') as name:
  d=Path(name);chosen=[cards[i] for i in [0,3,4,5,6,7,*range(8,len(cards))]];index=0
  small=[c.resize((800,450),Image.Resampling.LANCZOS) for c in chosen]
  for i,c in enumerate(small):
   for j in range(12):
    frame=c
    if i<len(small)-1 and j>=10:frame=Image.blend(c,small[i+1],(j-9)/2)
    frame.save(d/f'f{index:04d}.png');index+=1
  run(['ffmpeg','-hide_banner','-loglevel','error','-y','-framerate','8','-i',str(d/'f%04d.png'),'-filter_complex_threads','1','-filter_complex','[0:v]split[a][b];[a]palettegen=stats_mode=diff:max_colors=192[p];[b][p]paletteuse=dither=bayer:bayer_scale=3','-loop','0',str(out)])

def main():
 global FONT_ROOT
 ap=argparse.ArgumentParser(description=__doc__);ap.add_argument('--repo-root',type=Path,default=Path(__file__).resolve().parents[1]);ap.add_argument('--workspace-root',type=Path,required=True);ap.add_argument('--temp-root',type=Path,default=Path('/tmp'));ap.add_argument('--inputs',type=Path);ap.add_argument('--output',type=Path,required=True);ap.add_argument('--replace',action='append',default=[],metavar='KEY=PATH');ap.add_argument('--cloud-evidence',help='Override cloud proof version/mode caption when replacing verified captures');ap.add_argument('--cloud-panel',action='append',default=[],metavar='LABEL=PATH',help='Optional 3 or 4 verified cloud profile captures');ap.add_argument('--extra-panel',action='append',default=[],metavar='LABEL=PATH',help='Optional 1–4 verified new native PNG captures');ap.add_argument('--extra-title',default='More detail from actual geometry.');ap.add_argument('--extra-subtitle',default='Actual native captures; effects and details are illustrative.');ap.add_argument('--extra-evidence',help='Required caption for verified extra comparison captures');ap.add_argument('--extra-note',help='Verification note for a single actual extra panel');ap.add_argument('--proof-metrics',action='append',type=Path,default=[],help='Native HTTP proof metrics.json; validates and records matching source hashes/headers');ap.add_argument('--font-dir',type=Path,default=FONT_ROOT);ap.add_argument('--cards-only',action='store_true');ap.add_argument('--repository-optimize',action='store_true',help='Also create a compact full-size H.264 derivative and matching repo manifest');args=ap.parse_args();FONT_ROOT=args.font_dir
 if args.cards_only and args.repository_optimize:raise ValueError('--repository-optimize requires video generation')
 recipe=json.loads((args.inputs or args.repo_root/'docs/showcase/3d/showcase-inputs.json').read_text());replacements=dict(x.split('=',1) for x in args.replace)
 if any(k not in recipe['sources'] for k in replacements):raise ValueError('unknown replacement key')
 if (any(k.startswith('cloud-') for k in replacements) or args.cloud_panel) and not args.cloud_evidence:raise ValueError('cloud replacement requires verified --cloud-evidence caption')
 if args.cloud_panel and len(args.cloud_panel) not in (3,4):raise ValueError('provide 3 or 4 cloud panels')
 if args.extra_panel and (len(args.extra_panel) not in (1,2,3,4) or not args.extra_evidence):raise ValueError('provide 1–4 extra panels and --extra-evidence')
 roots={'repo':args.repo_root,'workspace':args.workspace_root,'temp':args.temp_root};sources={};records={};input_paths={};args.output.mkdir(parents=True,exist_ok=True)
 for key,entry in recipe['sources'].items():
  if args.cloud_panel and key.startswith('cloud-'):continue
  path=Path(replacements[key]) if key in replacements else roots[entry['root']]/entry['path'];image=Image.open(path).convert('RGB');sources[key]=image;input_paths[key]=path
  records[key]={'file':path.name,'size':list(image.size),'sha256':sha(path),'provenance':(args.cloud_evidence if key.startswith('cloud-') and key in replacements else entry['provenance']),'replacement':key in replacements}
 def add_panels(prefix,values,evidence):
  panels=[]
  for i,spec in enumerate(values):
   label,file=spec.split('=',1);path=Path(file);key=f'{prefix}-{i+1}';image=Image.open(path).convert('RGB');sources[key]=image;input_paths[key]=path
   records[key]={'file':path.name,'size':list(image.size),'sha256':sha(path),'provenance':evidence,'panel_label':label,'replacement':True};panels.append((key,label))
  return panels
 cloud_evidence=args.cloud_evidence or recipe['cloud_evidence'];cloud_panels=add_panels('cloud-profile',args.cloud_panel,cloud_evidence);extra_panels=add_panels('native-detail',args.extra_panel,args.extra_evidence)
 # Match optional actual HTTP proof metadata to the source files. For 2×2
 # mosaics verify every source tile hash/header and exact pixel assembly.
 for metric_path in args.proof_metrics:
  rows=json.loads(metric_path.read_text());entries={v['name']:v for v in rows if v.get('ok')}
  def evidence(v):return {'name':v['name'],'tile':v.get('tile'),'params':v.get('params',{}),'sha256':v['sha256'],'headers':{k:x for k,x in v.get('headers',{}).items() if k.startswith('x-map-3d-')}}
  for key,path in input_paths.items():
   name=path.stem
   if name in entries:
    v=entries[name];assert sha(path)==v['sha256'],f'HTTP proof hash mismatch: {key}';records[key]['native_http_proof']=evidence(v)
    if name.startswith('roof-z19-relief-') and 'roof-z19-relief-0' in entries:
     baseline=entries['roof-z19-relief-0'];base_path=metric_path.parent/'roof-z19-relief-0.png';assert sha(base_path)==baseline['sha256'],'roof baseline proof hash mismatch';records[key]['baseline_native_http_proof']=evidence(baseline);records[key]['byte_identical_to_baseline']=v['sha256']==baseline['sha256']
   elif name.endswith('-mosaic') and path.parent==metric_path.parent:
    prefix=name.removesuffix('-mosaic');tiles=[v for n,v in entries.items() if n.startswith(prefix+'-') and v.get('tile')]
    if len(tiles)==4:
     minx=min(v['tile'][1] for v in tiles);miny=min(v['tile'][2] for v in tiles);mosaic=Image.new('RGBA',(512,512));order=[]
     for v in sorted(tiles,key=lambda v:(v['tile'][2],v['tile'][1])):
      tile=metric_path.parent/(v['name']+'.png');assert sha(tile)==v['sha256'],f'HTTP component hash mismatch: {v["name"]}';im=Image.open(tile).convert('RGBA');assert im.size==(256,256);mosaic.paste(im,((v['tile'][1]-minx)*256,(v['tile'][2]-miny)*256));order.append(evidence(v))
     assert mosaic.tobytes()==Image.open(path).convert('RGBA').tobytes(),f'mosaic pixel mismatch: {key}';records[key]['native_http_mosaic_proof']=order
 for key in [k for k in records if k.startswith(('cloud-profile-','native-detail-'))]:
  if args.proof_metrics and not any(k in records[key] for k in ('native_http_proof','native_http_mosaic_proof')):raise ValueError(f'No matching verified HTTP proof metric for {key}')
 cards=make_cards(sources,cloud_evidence,cloud_panels,extra_panels,args.extra_title,args.extra_subtitle,args.extra_evidence,args.extra_note);card_dir=args.output/'cards';card_dir.mkdir(exist_ok=True)
 for i,card in enumerate(cards):card.save(card_dir/f'{i:02d}.png',compress_level=3)
 cards[0].save(args.output/'poster.webp',quality=90)
 if not args.cards_only:
  encode(cards,args.output/'showcase.mp4');gif(cards,args.output/'preview.gif')
 manifest={'schema':1,'kind':'Silent montage of actual captures; not screen recording or performance benchmark','cloud_evidence':cloud_evidence,'extra_evidence':args.extra_evidence,'extra_note':args.extra_note,'sources':records,'credits':['© OpenStreetMap contributors (ODbL 1.0); Geofabrik OSM extract','Produced using Copernicus WorldDEM-30 © DLR e.V. 2010–2014 and © Airbus Defence and Space GmbH 2014–2018 provided under COPERNICUS by the European Union and ESA; all rights reserved. The organisations in charge of the Copernicus programme by law or by delegation do not incur any liability for any use of the Copernicus WorldDEM-30.','IGN BD ORTHO / Géoplateforme (Licence Ouverte)','Poly Haven CC0 material/foliage derivatives; illustrative assets','Liquid Glass UI and RustMap Studio; original and source licenses retained'],'output':{}}
 for n in ('showcase.mp4','preview.gif','poster.webp'):
  f=args.output/n
  if f.exists():manifest['output'][n]={'bytes':f.stat().st_size,'sha256':sha(f)}
 (args.output/'source-provenance.json').write_text(json.dumps(manifest,ensure_ascii=False,indent=2)+'\n')
 if not args.cards_only:
  for n,limit in [('showcase.mp4',15*1024*1024),('preview.gif',5*1024*1024)]:
   if (args.output/n).stat().st_size>limit:raise ValueError(f'{n} exceeds release budget {limit}')
 if args.repository_optimize:
  repo_out=args.output/'repository';repo_out.mkdir(exist_ok=True)
  run(['ffmpeg','-hide_banner','-loglevel','error','-y','-i',str(args.output/'showcase.mp4'),'-an','-c:v','libx264','-preset','slow','-crf','26','-threads','4','-pix_fmt','yuv420p','-movflags','+faststart',str(repo_out/'showcase.mp4')])
  for n in ('preview.gif','poster.webp'):shutil.copy2(args.output/n,repo_out/n)
  original=manifest['output']['showcase.mp4'].copy();manifest['original_master']={**original,'note':'Full-quality original, not included in repository derivative bundle'}
  f=repo_out/'showcase.mp4';manifest['output']['showcase.mp4']={'bytes':f.stat().st_size,'sha256':sha(f),'derivative':'H.264 1080p CRF26 slow; no audio; same complete timeline'}
  (repo_out/'source-provenance.json').write_text(json.dumps(manifest,ensure_ascii=False,indent=2)+'\n')
 print('Showcase generated:',args.output,flush=True)
if __name__=='__main__':main()
