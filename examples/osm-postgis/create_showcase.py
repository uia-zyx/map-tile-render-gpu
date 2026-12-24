#!/usr/bin/env python3
"""Package actual WMS renders as attributed WebP images, map sheets, looping GIF and silent MP4 for GitHub."""
import argparse
from pathlib import Path
import subprocess
import tempfile
import textwrap
from PIL import Image, ImageDraw, ImageFont

p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--maps',type=Path,required=True)
p.add_argument('--assets',type=Path,required=True)
p.add_argument('--sheets',type=Path,required=True)
a=p.parse_args()
a.assets.mkdir(parents=True,exist_ok=True);a.sheets.mkdir(parents=True,exist_ok=True)
credits=(a.maps/'attribution.txt').read_text(encoding='utf-8')
ink='#243c34';paper='#f7f5eb';sub='#506b60'
regular='/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf';bold='/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf'
def font(size,heavy=False):return ImageFont.truetype(bold if heavy else regular,size)
def wrap(draw,text,x,y,width,size,color=sub):
    f=font(size);line=''
    for word in text.split():
        trial=(line+' '+word).strip()
        if line and draw.textlength(trial,font=f)>width:
            draw.text((x,y),line,font=f,fill=color);y+=size+5;line=word
        else:line=trial
    if line:draw.text((x,y),line,font=f,fill=color);y+=size+5
    return y
def sheet(name,title,subtitle,legend):
    image=Image.open(a.maps/(name+'.png')).convert('RGB');w,h=image.size
    margin=36;side=285;header=125;footer=125
    canvas=Image.new('RGB',(w+2*margin+side,h+header+footer),paper);d=ImageDraw.Draw(canvas)
    d.text((margin,24),'MAP TILE STUDIO  /  ТОПОГРАФИЯ',font=font(15,True),fill=sub)
    d.text((margin,53),title,font=font(38,True),fill=ink)
    d.text((margin,100),subtitle,font=font(15),fill=sub)
    d.rounded_rectangle((margin-1,header-1,margin+w+1,header+h+1),radius=0,outline='#738c7c',width=2)
    canvas.paste(image,(margin,header))
    sx=margin+w+25;sy=header+12
    d.text((sx,sy),'УСЛОВНЫЕ ЗНАКИ',font=font(15,True),fill=ink);sy+=48
    for label,kind,color in legend:
        if kind=='line':d.line((sx,sy+10,sx+40,sy+10),fill=color,width=3 if '100' in label else 2)
        elif kind=='point':d.ellipse((sx+15,sy+3,sx+26,sy+14),fill=color)
        elif kind=='tree':
            d.ellipse((sx+14,sy,sx+28,sy+14),outline=color,width=1)
            d.line((sx+21,sy+14,sx+21,sy+21),fill=color,width=1)
            d.line((sx+16,sy+21,sx+26,sy+21),fill=color,width=1)
        elif kind=='poi':
            d.line([(sx+14,sy+7),(sx+28,sy+7),(sx+30,sy+20),(sx+12,sy+20),(sx+14,sy+7)],fill=color,width=1)
            d.arc((sx+17,sy,sx+25,sy+12),180,360,fill=color,width=1)
        elif kind=='entrance':
            d.line([(sx+14,sy+20),(sx+14,sy+1),(sx+29,sy+1),(sx+29,sy+20)],fill=color,width=1)
            d.line((sx+25,sy+10,sx+10,sy+10),fill=color,width=1)
            d.line([(sx+15,sy+5),(sx+10,sy+10),(sx+15,sy+15)],fill=color,width=1)
        else:d.rectangle((sx,sy,sx+40,sy+18),fill=color,outline='#809080')
        d.text((sx+51,sy-1),label,font=font(13),fill=ink);sy+=34
    sy+=8
    sy=wrap(d,'Источник высот: Copernicus GLO30 DSM, ~30 м. Сечение 20 м; утолщённые горизонтали через 100 м.',sx,sy,side-30,14)
    sy+=11
    wrap(d,'Современная карта в стилистике условных знаков 1983 года. Не официальный топографический лист.',sx,sy,side-30,13)
    # North-up EPSG:3857 and visible attribution.
    d.line((sx+14,header+h-72,sx+14,header+h-26),fill=ink,width=2)
    d.polygon([(sx+14,header+h-82),(sx+7,header+h-64),(sx+21,header+h-64)],fill=ink)
    d.text((sx+30,header+h-76),'Север',font=font(13,True),fill=ink)
    d.line((margin,header+h+15,canvas.width-margin,header+h+15),fill='#b9c9b8',width=1)
    wrap(d,credits,margin,header+h+25,canvas.width-2*margin,11)
    canvas.save(a.sheets/(name+'-sheet.png'),optimize=True)

topo=[('Вода','fill','#aed8de'),('Лес / зелень','fill','#b6cb9a'),('Городские кварталы','fill','#bb8655'),('Здания','fill','#0e0e0e'),('Главная дорога','line','#f89547'),('Горизонталь 20 м','line','#946340'),('Основная 100 м','line','#865332'),('Высотная отметка','point','#151515')]
terrain=[('Вода','fill','#aed8de'),('Горизонталь 20 м','line','#946340'),('Основная 100 м','line','#865332'),('Высотная отметка','point','#151515')]
sheet('monaco-topographic-overview','Монако · топография','Обзорная карта · XYZ z15 · WMS / EPSG:3857',topo)
sheet('monaco-topographic-detail','Монако · городской фрагмент','Крупный план · XYZ z18 · WMS / EPSG:3857',topo+[('Дерево','tree','#151515'),('Магазин','poi','#151515')])
sheet('monaco-topographic-street-detail','Монако · детали улиц','Мелкие объекты · XYZ z19 · WMS / EPSG:3857',topo+[('Дерево','tree','#151515'),('Магазин','poi','#151515'),('Вход','entrance','#151515')])
sheet('monaco-terrain','Монако · рельеф','Цветовая основа, прозрачный свет и тень · XYZ z15',terrain)

for name,asset in [('monaco-topographic-overview','overview.webp'),('monaco-topographic-detail','detail.webp'),('monaco-terrain','terrain.webp')]:
    image=Image.open(a.maps/(name+'.png')).convert('RGB');image.thumbnail((960,960),Image.Resampling.LANCZOS)
    # Attributions are visible in page credits, plus the compact overlay here.
    draw=ImageDraw.Draw(image);draw.rectangle((0,image.height-24,image.width,image.height),fill=paper)
    draw.text((8,image.height-21),'© OpenStreetMap contributors · Copernicus DEM · Map Tile Studio',font=font(12),fill=ink)
    image.save(a.assets/asset,quality=78,method=6)
# Silent demo: the first two frames have identical WMS extents, followed by
# overview and city. Reproducible, not a fictional camera flight.
with tempfile.TemporaryDirectory() as tmp:
    tmp=Path(tmp)
    frames=[('monaco-relief-color','01  ЦВЕТНАЯ ОСНОВА'),('monaco-terrain','02  ТЕНИ И ГОРИЗОНТАЛИ'),('monaco-topographic-overview','03  ТОПОГРАФИЧЕСКАЯ КАРТА'),('monaco-topographic-detail','04  ГОРОДСКАЯ ДЕТАЛИЗАЦИЯ')]
    inputs=[]
    for i,(name,label) in enumerate(frames):
        source=Image.open(a.maps/(name+'.png')).convert('RGB')
        source.thumbnail((768,538),Image.Resampling.LANCZOS)
        frame=Image.new('RGB',(768,576),paper);frame.paste(source,((768-source.width)//2,0))
        draw=ImageDraw.Draw(frame);draw.text((14,539),label,font=font(15,True),fill=ink)
        draw.text((14,558),'© OpenStreetMap contributors · Copernicus DEM · WMS PNG',font=font(10),fill=sub)
        path=tmp/f'{i}.png';frame.save(path);inputs+=['-loop','1','-t','2.3','-i',str(path)]
    # Direct cuts preserve map legibility; no generated audio.
    subprocess.run(['ffmpeg','-hide_banner','-loglevel','error','-y',*inputs,'-filter_complex','[0:v][1:v][2:v][3:v]concat=n=4:v=1:a=0,format=yuv420p[v]','-map','[v]','-r','15','-c:v','libx264','-preset','medium','-crf','25','-movflags','+faststart',str(a.assets/'showcase.mp4')],check=True)

    palette=tmp/'palette.png'
    subprocess.run(['ffmpeg','-hide_banner','-loglevel','error','-y','-i',str(a.assets/'showcase.mp4'),'-vf','fps=2,scale=640:-1:flags=lanczos,palettegen=max_colors=112:stats_mode=diff','-frames:v','1',str(palette)],check=True)
    subprocess.run(['ffmpeg','-hide_banner','-loglevel','error','-y','-i',str(a.assets/'showcase.mp4'),'-i',str(palette),'-filter_complex','fps=2,scale=640:-1:flags=lanczos[x];[x][1:v]paletteuse=dither=bayer:bayer_scale=3:diff_mode=rectangle','-loop','0',str(a.assets/'demo.gif')],check=True)
# Use original WMS pixels as documentation visuals, not generated imagery.
subprocess.run(['ffmpeg','-hide_banner','-loglevel','error','-y','-i',str(a.maps/'monaco-topographic-overview.png'),'-vf','crop=1024:570:0:320','-c:v','libwebp','-quality','83',str(a.assets/'hero.webp')],check=True)
subprocess.run(['ffmpeg','-hide_banner','-loglevel','error','-y','-i',str(a.maps/'monaco-topographic-street-detail.png'),'-c:v','libwebp','-quality','85',str(a.assets/'streets-z19.webp')],check=True)
