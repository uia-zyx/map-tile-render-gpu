"""Diagnostic, actual full Geofabrik region; no project writes/manual activation."""
import base64,collections,gzip,hashlib,io,json,math,pathlib,re,socket,stat,subprocess,sys,time,urllib.error,urllib.parse,urllib.request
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
manifest_file=pathlib.Path('store/cache/tegola/export')/key/status.get('map','')/'export.json'
manifest=json.loads(manifest_file.read_text());assert manifest['source_manifest'].get('cache_layout') is None,'aggregate causal diagnostic profile';lim=manifest['source_manifest']['consumer_limits'];assert lim['decoded_layer_bytes']==33554432 and lim['decoded_project_bytes']==33554432 and lim['features']==20000 and lim['vertices_per_layer']==250000 and lim['compressed_bytes']==2097152 and lim['expanded_bytes']==8388608,lim
print('CAUCASUS_ADMISSION_PROFILE',json.dumps(lim,sort_keys=True),flush=True)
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
# Public Geofabrik CI fixture only. Capture the rejected producer bytes once
# after all normal cold/warm/restart HTTP evidence, never bypass validation
# and never commit a pending cache entry. No socket/token/path printed.
def capture_rejected_z10():
 z,x,y=10,642,374
 if (out/f'{phase}-{z}-{x}-{y}.pbf').exists():return
 root=pathlib.Path('store/cache/tegola');map_name=status.get('map','')
 assert re.fullmatch(r'rms_[0-9a-f]{24}',map_name)
 endpoint=root/'ipc'/f'{map_name}.sock'
 def rpc(payload):
  with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as conn:
   conn.settimeout(35);conn.connect(str(endpoint));conn.sendall(json.dumps(payload,separators=(',',':')).encode()+b'\n')
   with conn.makefile('rb') as stream:line=stream.readline(16385)
   assert len(line)<=16384 and line.endswith(b'\n');return json.loads(line)
 a=rpc({'op':'prepare','z':z,'x':x,'y':y})
 if not a.get('ok'):
  print('CAUCASUS_PUBLIC_CAPTURE_UNAVAILABLE',str(a.get('error','unknown'))[:80],flush=True);return
 token=a.get('token','');digest=a.get('sha256','');expected=f'.pending-{map_name}/{token}.pbf.gz'
 assert a.get('prepared') is True and not a.get('hit') and a.get('key')==f'{map_name}/{z}/{x}/{y}' and (a.get('z'),a.get('x'),a.get('y'))==(z,x,y)
 assert re.fullmatch(r'[0-9a-f]{32}',token) and re.fullmatch(r'[0-9a-f]{64}',digest) and a.get('staging_key')==expected
 try:
  size=a.get('bytes');assert type(size) is int and 0<size<=2*1024*1024
  cache=(root/'cache').resolve();path=cache/expected
  assert path.resolve()==path and stat.S_ISREG(path.lstat().st_mode)
  with path.open('rb') as file:raw=file.read(2*1024*1024+1)
  assert len(raw)==size and hashlib.sha256(raw).hexdigest()==digest
  (out/'public-z10-rejected-producer.pbf.gz').write_bytes(raw)
  print('CAUCASUS_PUBLIC_REJECTED_CAPTURE',size,digest,flush=True)
 finally:
  aborted=rpc({'op':'abort','token':token,'sha256':digest});assert aborted.get('ok') is True,'public diagnostic pending abort failed'
 assert not (root/'cache'/map_name/str(z)/str(x)/f'{y}.rms-proof.json').exists(),'invalid tile must not be published'

# Test-only standard protobuf wire oracle. It does not interpret/project map
# geometry, and is not part of the production native decoder. Compare exact
# encoded command streams and scalar dictionary values as a feature multiset.
def varint(buf,offset):
 value=0
 for shift in range(0,70,7):
  assert offset<len(buf),'truncated protobuf';b=buf[offset];offset+=1;value|=(b&127)<<shift
  if b<128:return value,offset
 raise AssertionError('oversized protobuf varint')
def fields(buf):
 offset=0
 while offset<len(buf):
  key,offset=varint(buf,offset);field=key>>3;wire=key&7;assert field
  if wire==0:value,offset=varint(buf,offset)
  else:
   if wire==2:size,offset=varint(buf,offset)
   else:assert wire in (1,5),wire;size=8 if wire==1 else 4
   assert size<=len(buf)-offset;value=buf[offset:offset+size];offset+=size
  yield field,wire,value
def packed(buf):
 values=[];offset=0
 while offset<len(buf):
  v,offset=varint(buf,offset);values.append(v)
 return values
def feature_signatures(raw):
 if raw.startswith(b'\x1f\x8b'):
  with gzip.GzipFile(fileobj=io.BytesIO(raw)) as stream:raw=stream.read(8*1024*1024+1)
 assert len(raw)<=8*1024*1024
 layers={}
 for f,w,layer in fields(raw):
  assert (f,w)==(3,2)
  parts=list(fields(layer));name=[v.decode() for field,_,v in parts if field==1];assert len(name)==1 and name[0] not in layers
  keys=[v for field,_,v in parts if field==3];values=[v for field,_,v in parts if field==4]
  features=collections.Counter()
  for field,_,feature in parts:
   if field!=2:continue
   tags=[];geometry=[];typ=[];identity=[]
   for n,wire,v in fields(feature):
    if n==1:identity.append(v)
    elif n==2:tags.extend(packed(v) if wire==2 else [v])
    elif n==3:typ.append(v)
    elif n==4:geometry.extend(packed(v) if wire==2 else [v])
   assert len(tags)%2==0 and len(typ)==1 and not identity,(name,typ,identity)
   props=tuple(sorted((keys[tags[i]],values[tags[i+1]]) for i in range(0,len(tags),2)))
   features[(typ[0],tuple(geometry),props)]+=1
  layers[name[0]]=features
 return layers

# Independently execute the exact compiler-produced SQL by physical group,
# against the same disposable imported source through a read-only transaction.
# No query text or credentials belong in diagnostic output. Count actual emitted
# non-null MVT geometry and expanded standard wire size, not estimates.
def independent_groups():
 manifest_file=pathlib.Path('store/cache/tegola/export')/key/status.get('map','')/'export.json'
 if not re.fullmatch(r'rms_[0-9a-f]{24}',status.get('map','')) or not manifest_file.is_file():
  fail.append('independent source manifest unavailable');print('CAUCASUS_GROUP_ORACLE_UNAVAILABLE',flush=True);return
 export=json.loads(manifest_file.read_text());groups=export['source_manifest']['layers'];assert 1<=len(groups)<=24
 # Exact public compatible fixture manifest contains no DSN; preserve its
 # source contract for native offline replay, not any private operator config.
 assert export['source_manifest']['project']=='example-tegola-base'
 (out/'public-fixture-export.json').write_text(json.dumps(export,sort_keys=True))
 rejected_groups=[]
 deadline=time.monotonic()+240;report=[]
 for z,x,y in [(9,321,187),(8,160,93),(10,642,374),(14,10273,6004)]:
  actual_path=out/f'{phase}-{z}-{x}-{y}.pbf';actual=feature_signatures(actual_path.read_bytes()) if actual_path.exists() else None
  if actual is not None and set(actual)-{g['name'] for g in groups}:fail.append(([z,x,y],'unknown PBF group'))
  for group in groups:
   name=group['name'];assert re.fullmatch(r'l_[0-9a-f]+',name)
   if time.monotonic()>deadline:
    print('CAUCASUS_GROUP_ORACLE_DEADLINE',flush=True);break
   envelope=f'ST_TileEnvelope({z},{x},{y})'
   metres=40075016.685578488/(256*(2**z));sql=group['sql']
   for a,b in [('!Z!',str(z)),('!X!',str(x)),('!Y!',str(y)),('!BBOX!',envelope),('!PIXEL_WIDTH!',str(metres)),('!PIXEL_HEIGHT!',str(metres))]:sql=sql.replace(a,b)
   assert not re.search(r'![A-Z_]+!',sql)
   q=("BEGIN READ ONLY; SET LOCAL ROLE region_reader; SET LOCAL statement_timeout='10000ms'; "
      f"WITH selected_rows AS MATERIALIZED ({sql}), attrs AS ("
      "SELECT coalesce(sum(octet_length(p.key)+CASE WHEN jsonb_typeof(p.value)='string' THEN octet_length(p.value #>> '{}') ELSE 24 END+16),0) AS bytes "
      "FROM selected_rows AS q CROSS JOIN LATERAL jsonb_each(to_jsonb(q)-'geom') AS p WHERE geom IS NOT NULL AND NOT ST_IsEmpty(geom) AND p.value<>'null'::jsonb), "
      f"encoded AS (SELECT ST_AsMVT(selected_rows,'{name}',4096,'geom',NULL) AS pbf FROM selected_rows) "
      "SELECT json_build_object('source_rows',count(*),'encoded_rows',count(*) FILTER(WHERE geom IS NOT NULL AND NOT ST_IsEmpty(geom)),"
      "'clipped_vertices_including_ring_closure',coalesce(sum(ST_NPoints(geom)),0),'property_budget_bytes',(SELECT bytes FROM attrs),"
      "'native_geometry_upper_estimate',64*coalesce(sum(ST_NPoints(geom)),0)+96*count(*) FILTER(WHERE geom IS NOT NULL AND NOT ST_IsEmpty(geom))+(SELECT bytes FROM attrs),"
      "'expanded_bytes',(SELECT octet_length(pbf) FROM encoded),'oracle_pbf',(SELECT CASE WHEN octet_length(pbf)<=8388608 THEN encode(pbf,'base64') END FROM encoded)) FROM selected_rows; ROLLBACK")
   started=time.monotonic();row={'tile':[z,x,y],'group':name,'geometry':group['geometry_type'],'members':len(group.get('members',{}))}
   try:
    proc=subprocess.run(['docker','compose','exec','-T','db','psql','-XqAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','regional','-c',q],capture_output=True,text=True,timeout=15)
    if proc.returncode==0:
     fields_out=json.loads(proc.stdout.strip());encoded=fields_out.pop('oracle_pbf',None);row.update(fields_out)
     if encoded is not None:
      raw=base64.b64decode(encoded);expected=feature_signatures(raw).get(name,collections.Counter());row['oracle_features']=sum(expected.values())
      if z==10:
       assert len(raw)<=8*1024*1024;rejected_groups.append(raw);(out/f'public-z10-{name}.pbf').write_bytes(raw)
      if actual is not None:
       observed=actual.get(name,collections.Counter());row['actual_features']=sum(observed.values());row['exact_feature_multiset']=observed==expected
       if observed!=expected:fail.append(([z,x,y],name,'independent exact feature multiset mismatch'))
     elif actual is not None:fail.append(([z,x,y],name,'independent PBF oracle size budget'))
    else:row['error']='statement_timeout' if 'statement timeout' in proc.stderr.lower() else 'read_only_group_query_failed'
   except subprocess.TimeoutExpired:row['error']='bounded_diagnostic_timeout'
   if actual is not None and 'error' in row:fail.append(([z,x,y],name,'independent oracle unavailable',row['error']))
   row['ms']=round((time.monotonic()-started)*1000,2);report.append(row);print('CAUCASUS_GROUP_ORACLE',json.dumps(row,separators=(',',':')),flush=True)
  if time.monotonic()>deadline:break
 if len(report)!=4*len(groups):fail.append('independent group oracle incomplete')
 if len(rejected_groups)==len(groups):
  aggregate=b''.join(rejected_groups);assert len(aggregate)<=8*1024*1024
  (out/'public-z10-independent-aggregate.pbf').write_bytes(aggregate)
  staged=out/'public-z10-rejected-producer.pbf.gz'
  if staged.exists():
   actual=feature_signatures(staged.read_bytes());expected=feature_signatures(aggregate)
   print('CAUCASUS_PUBLIC_REJECTED_ORACLE_MATCH',actual==expected,flush=True)
 (out/'independent-groups.json').write_text(json.dumps(report,indent=2))
if phase=='restart':
 capture_rejected_z10();independent_groups()
assert not fail,fail
print('CAUCASUS_ACTUAL_PASS',phase,len(tiles),stats(),flush=True)
