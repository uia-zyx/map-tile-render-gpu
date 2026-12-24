#!/usr/bin/env python3
"""Render real server WMS images in exact XYZ-aligned blocks, staying within tile budget."""
import argparse
import io
import json
import math
from pathlib import Path
import time
import urllib.parse
import urllib.request
from PIL import Image

HALF=20037508.342789244

def tile_xy(lon,lat,z):
    n=2**z
    return (int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n))

def render(base, layers, center, z, nx, ny):
    cx,cy=tile_xy(*center,z);x0,y0=cx-nx//2,cy-ny//2
    span=2*HALF/2**z
    ids=','.join(l['id'] for l in layers if l['visible'] and l['min_zoom']<=z<=l['max_zoom'])
    target=Image.new('RGB',(nx*256,ny*256),'#f8f4e7')
    def block(x,y):
        w,h=min(2,nx-x),min(2,ny-y)
        a,b=x0+x,y0+y
        bbox=[-HALF+a*span,HALF-(b+h)*span,-HALF+(a+w)*span,HALF-b*span]
        q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,bbox)),WIDTH=w*256,HEIGHT=h*256,LAYERS=ids,STYLES='',FORMAT='image/png',TRANSPARENT='FALSE',BGCOLOR='0xF8F4E7'))
        for attempt in range(4):
            try:
                with urllib.request.urlopen(base+'/wms?'+q,timeout=120) as r:
                    if r.headers.get_content_type()!='image/png':raise ValueError(r.read()[:500])
                    img=Image.open(io.BytesIO(r.read())).convert('RGB')
                    if img.size!=(w*256,h*256):raise ValueError('bad size')
                    return x,y,img
            except Exception:
                if attempt==3:raise
                time.sleep(2**attempt)
    # Sequential blocks keep the WMS request's own work pool below its budget.
    for y in range(0,ny,2):
        for x in range(0,nx,2):
            a,b,img=block(x,y);target.paste(img,(a*256,b*256))
            print(f'z{z}: block {x},{y} ({ids})',flush=True)
    return target

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--url',default='http://127.0.0.1:8080');p.add_argument('--out',required=True,type=Path);a=p.parse_args()
    base=a.url.rstrip('/');a.out.mkdir(parents=True,exist_ok=True)
    with urllib.request.urlopen(base+'/layers') as r:layers=json.load(r)
    with urllib.request.urlopen(base+'/healthz') as r:health=json.load(r)
    (a.out/'attribution.txt').write_text(health.get('attribution') or '',encoding='utf-8')
    for name,center,z,nx,ny,select in [
        ('monaco-topographic-overview',(7.432,43.739),15,4,4,None),
        ('monaco-topographic-detail',(7.425,43.737),17,4,3,None),
        ('monaco-terrain',(7.422,43.744),15,4,3,{'relief','hillshade','contours','index-contours','coastline','water','heights'}),
        ('monaco-relief-color',(7.422,43.744),15,4,3,{'relief','coastline','water'}),
    ]:
        image=render(base,[l for l in layers if not select or l['id'] in select],center,z,nx,ny)
        image.save(a.out/(name+'.png'))
        print('Saved',name,flush=True)
if __name__=='__main__':main()
