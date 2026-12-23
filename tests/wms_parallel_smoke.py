"""Real WMS composition parity with direct XYZ on a 2x2 aligned map, CPU.
Uses only the bounded local demo. No network except test server.
"""
import io,json,math,sys,urllib.request,urllib.parse,concurrent.futures
from PIL import Image,ImageChops
base=sys.argv[1].rstrip('/')
def get(path):return urllib.request.urlopen(base+path,timeout=70).read()
def png(path):return Image.open(io.BytesIO(get(path))).convert('RGBA')
R=20037508.342789244
z=14;n=2**z
lon,lat=37.6,55.75
x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
span=2*R/n
bbox=(-R+x*span,R-(y+2)*span,-R+(x+2)*span,R-y*span)
# Explicitly chosen layers with different colours and geographic coverage.
meta={l['id']:l for l in json.loads(get('/layers'))};ids=['forest','roads','buildings']
# Direct tiles once, then compare actual WMS in two different orders.
tasks=[(layer,xx,yy) for layer in ids for xx in range(x,x+2) for yy in range(y,y+2)]
def request_tile(task):
 layer,xx,yy=task
 return task,png(f'/tiles/{layer}/{z}/{xx}/{yy}.png?renderer=cpu')
with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:tiles=dict(pool.map(request_tile,tasks))
def composite(order):
 canvas=Image.new('RGBA',(512,512),(0,0,0,0))
 for layer in order:
  opacity=meta[layer]['opacity']
  for xx in range(x,x+2):
   for yy in range(y,y+2):
    tile=tiles[(layer,xx,yy)].copy()
    if opacity!=1:tile.putalpha(tile.getchannel('A').point(lambda v:round(v*opacity)))
    canvas.alpha_composite(tile,((xx-x)*256,(yy-y)*256))
 return canvas
def wms(order):
 q=dict(SERVICE='WMS',VERSION='1.3.0',REQUEST='GetMap',CRS='EPSG:3857',BBOX=','.join(map(str,bbox)),WIDTH=512,HEIGHT=512,LAYERS=','.join(order),STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu')
 return png('/wms?'+urllib.parse.urlencode(q))
for order in [ids,ids[::-1]]:
 a=wms(order);b=composite(order)
 assert a.size==b.size==(512,512) and a.getchannel('A').getbbox()
 assert all(px[3] or px[:3]==(0,0,0) for px in a.getdata()),"non-canonical hidden RGB in WMS"
 # PIL quantizes layer opacity to byte before blending. Rust keeps float opacity
 # until after alpha compositing. Compare meaningful pixels, not RGB of alpha=0.
 # Actual demo layers' opacity is 1 where this check is exact, otherwise <=2 LSB.
 premul_a=Image.new('RGB',a.size);premul_a.paste(a,mask=a.getchannel('A'));premul_b=Image.new('RGB',b.size);premul_b.paste(b,mask=b.getchannel('A'))
 maxdiff=max(max(v) for v in ImageChops.difference(premul_a,premul_b).getextrema())
 adiff=ImageChops.difference(a.getchannel('A'),b.getchannel('A')).getextrema()[1]
 print('order',order,'WMS/XYZ max premul rgb delta',maxdiff,'alpha delta',adiff)
 assert maxdiff<=2 and adiff<=2,(order,maxdiff,adiff)
print('WMS parallel 2x2 tile composition PASS')
