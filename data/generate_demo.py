"""Generate deterministic synthetic map data, not a real survey."""
import json, math, random
from pathlib import Path
random.seed(48)
root=Path(__file__).parent
lon0,lat0=37.6,55.75
def ll(p):
 x,y=p
 return [round(lon0+x*.0000145,7),round(lat0+y*.00000898,7)]
def feat(typ,coords,**properties):
 return dict(type='Feature',properties=properties,geometry=dict(type=typ,coordinates=coords))
def line(points,**p):return feat('LineString',[ll(v) for v in points],**p)
def polygon(points,**p):return feat('Polygon',[[ll(v) for v in points+[points[0]]]],**p)
def ring(cx,cy,rx,ry,phase=0):
 return [(cx+rx*(1+.11*math.sin(3*t+phase))*math.cos(t),cy+ry*(1+.07*math.sin(4*t+phase))*math.sin(t)) for t in (math.tau*i/64 for i in range(64))]
def save(name,features):
 (root/f'{name}.geojson').write_text(json.dumps(dict(type='FeatureCollection',features=features),ensure_ascii=False,separators=(',',':'))+'\n')
forest=[polygon(ring(-900,470,800,540,.7),natural='wood'),polygon(ring(1150,-730,620,450,1.4),natural='wood'),polygon(ring(-450,-1080,470,300,2.4),natural='wood')]
water=[polygon(ring(1020,650,510,340,.3),natural='water')]
river=[(x,140+85*math.sin(x/250)+x*.05) for x in range(-2000,2001,30)]
water.append(polygon([(x,y+30) for x,y in river]+[(x,y-30) for x,y in river[::-1]],water='river'))
contours=[]
for i in range(1,11):
 p=ring(-1220,-470,100+i*80,65+i*48,i*.1);contours.append(line(p+[p[0]],elevation=100+i*10))
roads=[]
for x in range(-700,701,175):
 roads.append(line([(x,-750),(x+18,-350),(x-22,-10),(x+5,380),(x,890)],highway='residential'))
for y in range(-700,701,175):
 roads.append(line([(-900,y),(-450,y+8),(0,y),(470,y-12),(920,y+6)],highway='residential'))
roads.extend([line([(-1800,-500),(-950,-350),(-700,-270),(0,-160),(970,100),(1800,410)],highway='primary'),line([(-240,-1300),(-100,-760),(0,-160),(50,600),(300,1500)],highway='primary')])
buildings=[]
for x in range(-660,661,175):
 for y in range(-665,661,175):
  if abs(y-140)<120:continue
  for i in range(4):
   for j in range(2):
    cx=x+20+i*32+random.uniform(-5,5);cy=y+24+j*52+random.uniform(-6,6)
    w=random.uniform(14,32);h=random.uniform(18,37)
    buildings.append(polygon([(cx,cy),(cx+w,cy),(cx+w,cy+h),(cx,cy+h)],building='yes'))
points=[feat('Point',ll((x,y)),name=name) for x,y,name in [(-580,-400,'Школа'),(180,460,'Парк'),(-90,-460,'Поликлиника'),(640,-160,'Вокзал'),(820,680,'Причал')]]
for name,data in [('forest',forest),('water',water),('contours',contours),('roads',roads),('buildings',buildings),('points',points)]:save(name,data)
