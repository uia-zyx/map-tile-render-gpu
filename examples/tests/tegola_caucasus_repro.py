"""Diagnostic, actual full Geofabrik region; no project writes/manual activation."""
import hashlib,io,json,math,pathlib,subprocess,sys,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
base=sys.argv[1].rstrip('/');out=pathlib.Path(sys.argv[2]);phase=sys.argv[3]
out.mkdir(parents=True,exist_ok=True)
def get(path):
 start=time.monotonic()
 try:
  with urllib.request.urlopen(base+path,timeout=180) as r: return r.status,r.headers.get_content_type(),r.read(),round((time.monotonic()-start)*1000,2)
 except urllib.error.HTTPError as e:return e.code,e.headers.get_content_type(),e.read(),round((time.monotonic()-start)*1000,2)
def obj(path):
 code,_,body,_=get(path);assert code==200,(path,code);return json.loads(body)
def stats():
 q="""SELECT json_build_object('mvt',coalesce(sum(calls) FILTER (WHERE query ILIKE '%ST_AsMVT(%'),0),'direct',coalesce(sum(calls) FILTER (WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED'),0)) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='region_reader')"""
 return json.loads(subprocess.check_output(['docker','compose','exec','-T','db','psql','-XqAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','regional','-c',q],text=True))
key='example-tegola-base';prefix='/api/projects/'+key
listing=obj('/api/projects');saved=obj(prefix);status=obj(prefix+'/tegola/status');draft=saved['active']
view=draft['view'];z=view['zoom'];n=2**z;x=int((view['lon']+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(view['lat'])))/math.pi)/2*n)
startup=[z,x,y]
print('CAUCASUS_DEFAULT',listing.get('default_project'), 'active',status.get('selected'), 'available',status.get('available'),'startup',startup,flush=True)
rows=[];fail=[];ids=','.join(l['id'] for l in draft['nodes']);tiles=list(dict.fromkeys([(z,x,y),(9,321,187),(14,10273,6004),(14,10274,6004),(14,10273,6005),(8,160,93),(10,642,374)]))
if listing.get('default_project')!=key:fail.append('default not advertised')
if not(status.get('available') is True and status.get('selected') is True and status.get('maplibre_unsupported') is False):fail.append('active runtime unavailable')
def request(kind,tile,layers=None):
 z,x,y=tile
 if kind=='pbf':path=prefix+f'/tegola/tiles/{z}/{x}/{y}.pbf?'+urllib.parse.urlencode({'map':status.get('map',''),'rev':saved['revision']})
 else:path=prefix+f'/composite/{z}/{x}/{y}.png?'+urllib.parse.urlencode({'layers':layers or ids,'renderer':'cpu'})
 before=stats();code,content,body,ms=get(path);after=stats()
 row={'kind':kind,'tile':tile,'layers':layers,'status':code,'content_type':content,'bytes':len(body),'ms':ms,'before':before,'after':after,'sha256':hashlib.sha256(body).hexdigest()}
 if code!=200:
  try:
   obj=json.loads(body);row['error']={k:obj[k] for k in ('code','stage','layer','layer_id','request_id','retryable') if k in obj}
  except (ValueError,TypeError):row['error']='non-JSON response'
 elif kind=='png':
  image=Image.open(io.BytesIO(body));assert image.size==(256,256);assert content=='image/png';image.verify()
 elif kind=='pbf':assert content=='application/vnd.mapbox-vector-tile'
 print('CAUCASUS_TILE',json.dumps(row,separators=(',',':')),flush=True);rows.append(row)
 if code==200 and layers is None:(out/f'{phase}-{z}-{x}-{y}.{kind}').write_bytes(body)
 return row
for tile in tiles:
 for kind in ('pbf','png'):
  a=request(kind,tile);b=request(kind,tile)
  if a['status']!=200 or b['status']!=200:fail.append((tile,kind,'HTTP',a['status'],b['status']))
  elif a['sha256']!=b['sha256'] or b['before']!=b['after']:fail.append((tile,kind,'warm bytes/SQL invariant'))
  if a['after']['direct']!=0 or b['after']['direct']!=0:fail.append((tile,kind,'direct SQL'))
  if phase=='restart' and a['status']==200:
   z,x,y=tile;prior=out/f'initial-{z}-{x}-{y}.{kind}'
   if prior.exists() and hashlib.sha256(prior.read_bytes()).hexdigest()!=a['sha256']:fail.append((tile,kind,'restart differs'))
   if a['before']!=a['after']:fail.append((tile,kind,'restart SQL'))
 if any(r['tile']==tile and r['kind']=='png' and r['status']!=200 for r in rows):
  # Narrow failed visible layers without modifying project, caching or data.
  for layer in ('places','overview-other-areas'):
   if layer in ids.split(','):request('png',tile,layer)
(out/f'{phase}-report.json').write_text(json.dumps({'default':listing.get('default_project'),'selected':status.get('selected'),'available':status.get('available'),'startup':startup,'rows':rows,'fail':fail},indent=2))
assert not fail,fail
print('CAUCASUS_ACTUAL_PASS',phase,len(tiles),stats(),flush=True)
