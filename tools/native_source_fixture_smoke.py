"""Fixture-only HTTP smoke; creates/edits a disposable project on the selected test server.
Never run against a production project slug or a server outside your authority.
"""
import argparse,urllib.request,json,time,io,hashlib
from pathlib import Path
from PIL import Image
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument("--base",required=True)
parser.add_argument("--output",required=True,type=Path)
parser.add_argument("--label",required=True)
parser.add_argument("--project-slug",required=True)
parser.add_argument("--tile",nargs=3,type=int,default=[16,34120,23896],metavar=("Z","X","Y"))
parser.add_argument("--png-layer",default="buildings")
parser.add_argument("--pbf-layer",default="green")
parser.add_argument("--scene-layers",default="buildings,minor-roads")
parser.add_argument("--expected-native-layers",type=int,default=37)
args=parser.parse_args()
base=args.base.rstrip("/");label=args.label;out=args.output;out.mkdir(parents=True,exist_ok=True)
z,x,y=args.tile;tile=f"{z}/{x}/{y}";project="/api/projects/"+args.project_slug
results={}
def request(path,method='GET',data=None,headers=None):
 t=time.perf_counter(); req=urllib.request.Request(base+path,data=json.dumps(data).encode() if data is not None else None,method=method,headers={"Origin":base,"Content-Type":"application/json",**(headers or {})})
 with urllib.request.urlopen(req,timeout=90) as r:
  b=r.read(); h=dict(r.headers); ms=(time.perf_counter()-t)*1000.; print(label,path,r.status,len(b),round(ms,2),h.get('x-map-3d-backend'),flush=True);return b,h,ms
def save(path,name):
 b,h,ms=request(path); (out/(label+'-'+name)).write_bytes(b);results[name]={"bytes":len(b),"sha256":hashlib.sha256(b).hexdigest(),"ms":ms,"headers":h};return b,h
def json_get(path):return json.loads(request(path)[0])
def fields(data):
 i=0
 def varint():
  nonlocal i
  result=0
  for shift in range(0,70,7):
   assert i<len(data);b=data[i];i+=1;result|=(b&127)<<shift
   if b<128:return result
  raise ValueError('varint')
 while i<len(data):
  tag=varint();wire=tag&7
  if wire==0:value=varint()
  elif wire==2:
   n=varint(); assert n<=len(data)-i;value=data[i:i+n];i+=n
  elif wire in (1,5): n=8 if wire==1 else 4;value=data[i:i+n];i+=n
  else:raise ValueError('wire')
  yield tag>>3,value
def count_mvt(b):
 count=0
 for n,l in fields(b):
  if n==3:
   for f,value in fields(l):
    if f==2:
     assert any(k==4 and len(v)>0 for k,v in fields(value));count+=1
 return count
layers=json_get('/layers')
native=[l for l in layers if l['kind'] in ('clickhouse','geoparquet')]
assert len(native)==args.expected_native_layers and all(l['source_access']=='direct-uncached' and l['source_revision'] for l in native)
assert all(not any(k in l for k in ('dsn','dsn_env','password','path','user_env','password_env')) for l in native)
results['metadata']={'native_layers':len(native),'source_access':native[0]['source_access']}
b,_=save(f'/tiles/{args.png_layer}/{tile}.png?renderer=cpu','buildings.png')
im=Image.open(io.BytesIO(b)).convert('RGBA');assert im.size==(256,256) and im.getextrema()[3]==(0,255)
b2,_=save(f'/tiles/{args.png_layer}/{tile}.png?renderer=cpu','buildings-repeat.png');assert b==b2
pbf,_=save(f'/mvt/{args.pbf_layer}/{tile}.pbf','green.pbf');count=count_mvt(pbf);assert count>0;results['green.pbf']['features']=count;print(label,'MVT actual feature count',count,flush=True)
url=f'/tiles3d/{tile}.png?layers={args.scene_layers}&tilt=45&azimuth=135&dem=off&quality=performance&light_quality=0&weather=clear&renderer=raster'
b,h=save(url,'3d.png');im=Image.open(io.BytesIO(b)).convert('RGBA');assert im.size==(256,256) and any(lo<hi for lo,hi in im.getextrema()[:3]);assert h.get('x-map-3d-backend')=='cpu-reference';assert h.get('x-map-3d-cache')=='rendered'
# Verify both static config and project-driven saved inherited predicate.
created,_h,_=request(project,'POST',{'title':'Native fixture','clone_configured':True})
print(label,'project created',flush=True)
saved=json_get(project);draft=saved['active']
node=next(n for n in draft['nodes'] if n['id']==args.png_layer)
node['filter']={'op':'eq','column':'name','value':'__definitely_absent_native_fixture__'}
request(project,'PUT',draft,{'If-Match':saved['revision']})
b,_=save(f'{project}/tiles/{args.png_layer}/{tile}.png?renderer=cpu','project-filtered.png')
assert Image.open(io.BytesIO(b)).convert('RGBA').getextrema()[3]==(0,0)
results['project_filter']='configured alias inherited filter and source filter combined; expected empty tile'
(out/(label+'-metrics.json')).write_text(json.dumps(results,indent=2))
