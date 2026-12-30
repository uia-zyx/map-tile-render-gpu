"""Diagnostic, actual full Geofabrik region; no project writes/manual activation."""
import hashlib,io,json,math,pathlib,re,subprocess,sys,time,urllib.error,urllib.parse,urllib.request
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
   obj=json.loads(body);row['error']={k:obj[k] for k in ('code','stage','layer','layer_id','request_id','retryable','phase','cause','class','source_xyz','target_xyz','encoded_bytes','expanded_bytes','sqlstate') if k in obj}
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
  for layer in ('places','overview-other-areas','overview-landuse','landuse'):
   if layer in ids.split(','):request('png',tile,layer)
(out/f'{phase}-report.json').write_text(json.dumps({'default':listing.get('default_project'),'selected':status.get('selected'),'available':status.get('available'),'startup':startup,'rows':rows,'fail':fail},indent=2))
# Independently execute the exact compiler-produced SQL by physical group,
# against the same disposable imported source through a read-only transaction.
# No query text or credentials belong in diagnostic output. Count actual emitted
# non-null MVT geometry and expanded standard wire size, not estimates.
def independent_groups():
 manifest_file=pathlib.Path('store/cache/tegola/export')/key/status.get('map','')/'export.json'
 if not re.fullmatch(r'rms_[0-9a-f]{24}',status.get('map','')) or not manifest_file.is_file():
  print('CAUCASUS_GROUP_ORACLE_UNAVAILABLE',flush=True);return
 groups=json.loads(manifest_file.read_text())['source_manifest']['layers'];assert 1<=len(groups)<=24
 deadline=time.monotonic()+240;report=[]
 for z,x,y in [(9,321,187),(8,160,93),(10,642,374),(14,10273,6004)]:
  for group in groups:
   name=group['name'];assert re.fullmatch(r'l_[0-9a-f]+',name)
   if time.monotonic()>deadline:
    print('CAUCASUS_GROUP_ORACLE_DEADLINE',flush=True);break
   envelope=f'ST_TileEnvelope({z},{x},{y})'
   metres=40075016.685578488/(256*(2**z));sql=group['sql']
   for a,b in [('!Z!',str(z)),('!X!',str(x)),('!Y!',str(y)),('!BBOX!',envelope),('!PIXEL_WIDTH!',str(metres)),('!PIXEL_HEIGHT!',str(metres))]:sql=sql.replace(a,b)
   assert not re.search(r'![A-Z_]+!',sql)
   q=("BEGIN READ ONLY; SET LOCAL ROLE region_reader; SET LOCAL statement_timeout='10000ms'; "
      f"WITH selected_rows AS MATERIALIZED ({sql}) SELECT json_build_object('source_rows',count(*),'encoded_rows',count(*) FILTER(WHERE geom IS NOT NULL AND NOT ST_IsEmpty(geom)),'expanded_bytes',octet_length(ST_AsMVT(selected_rows,'{name}',4096,'geom',NULL))) FROM selected_rows; ROLLBACK")
   started=time.monotonic();row={'tile':[z,x,y],'group':name,'geometry':group['geometry_type'],'members':len(group.get('members',{}))}
   try:
    proc=subprocess.run(['docker','compose','exec','-T','db','psql','-XqAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','regional','-c',q],capture_output=True,text=True,timeout=15)
    if proc.returncode==0:row.update(json.loads(proc.stdout.strip()))
    else:row['error']='statement_timeout' if 'statement timeout' in proc.stderr.lower() else 'read_only_group_query_failed'
   except subprocess.TimeoutExpired:row['error']='bounded_diagnostic_timeout'
   row['ms']=round((time.monotonic()-started)*1000,2);report.append(row);print('CAUCASUS_GROUP_ORACLE',json.dumps(row,separators=(',',':')),flush=True)
  if time.monotonic()>deadline:break
 (out/'independent-groups.json').write_text(json.dumps(report,indent=2))
if phase=='restart':independent_groups()
assert not fail,fail
print('CAUCASUS_ACTUAL_PASS',phase,len(tiles),stats(),flush=True)
