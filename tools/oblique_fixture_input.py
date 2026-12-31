"""Emit original checked-in synthetic OSM-like fixture meshes for native core benchmark.
All building heights are explicitly illustrative estimates (10–28 m), not measured.
Run from any directory; stdout feeds tools/oblique_fixture_render.rs.
"""
import json, math
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
WORLD=20037508.342789244
p=lambda xy:(WORLD*xy[0]/180, WORLD*math.log(math.tan(math.pi/4+math.radians(xy[1])/2))/math.pi)
z=16; n=1<<z
cx,cy=p((37.601,55.75)); tx=int((cx+WORLD)/(2*WORLD)*n)-2; ty=int((WORLD-cy)/(2*WORLD)*n)-2
print('tile',z,tx,ty,4)
def triangles(points):
 def edge(a,b,c):return (b[0]-a[0])*(c[1]-a[1])-(b[1]-a[1])*(c[0]-a[0])
 origin=points[0]; area=sum(edge(origin, a,b) for a,b in zip(points,points[1:]+points[:1])); sign=1 if area>0 else -1
 ids=list(range(len(points)))
 while len(ids)>3:
  found=False
  for i,b in enumerate(ids):
   a,c=ids[i-1],ids[(i+1)%len(ids)];A,B,C=[points[v] for v in (a,b,c)]
   if sign*edge(A,B,C)<=1e-8:continue
   if any(min(sign*edge(A,B,points[k]),sign*edge(B,C,points[k]),sign*edge(C,A,points[k]))>=-1e-8 for k in ids if k not in (a,b,c)):continue
   yield A,B,C;ids.pop(i);found=True;break
  if not found: raise ValueError('fixture triangulation failed')
 yield tuple(points[k] for k in ids)
def flat(x):return ' '.join(str(v) for p in x for v in p)
def features(name):return json.loads((ROOT/'data'/f'{name}.geojson').read_text())['features']
for order,name,color in [(1,'forest',(145,172,111)),(2,'water',(119,174,197))]:
 for feature in features(name):
  assert len(feature['geometry']['coordinates'])==1,'fixture polygons only, no holes'
  ring=[p(x) for x in feature['geometry']['coordinates'][0][:-1]]
  for triangle in triangles(ring): print('tri',*color,order,flat(triangle))
for feature in features('roads'):
 line=[p(x) for x in feature['geometry']['coordinates']]
 print('road',187,184,167,3,14,flat(line))
for i,feature in enumerate(features('buildings')):
 ring=[p(x) for x in feature['geometry']['coordinates'][0][:-1]]
 assert len(ring)==4
 print('building',191+((i%5)*7),153+(i%3)*9,117+(i%4)*8,4,10+((i*17)%7)*3,flat(ring))
