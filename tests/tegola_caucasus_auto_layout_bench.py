"""Real same-source cache layout benchmark. No production config changes.
Three physical layouts share identical logical style/source semantics:
aggregate query groups in one file, grouped files, and per-leaf files.
All HTTP PNG measurements disable final PNG cache to expose vector work.
"""
import base64,collections,concurrent.futures,gzip,hashlib,io,json,math,os,pathlib,re,struct,subprocess,sys,threading,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
BASE=sys.argv[1].rstrip('/');OUT=pathlib.Path(sys.argv[2]).resolve();MODE=sys.argv[3];ROUND=sys.argv[4];PHASE=sys.argv[5]
OUT.mkdir(parents=True,exist_ok=True)
CACHE=pathlib.Path(os.environ['MAP_CACHE_HOST_DIR'])/'tegola'
PREFIX='/api/projects/example-tegola-base';A=[(9,321,187),(10,642,374),(14,10274,6004),(18,164380,96075)]
def request(path,method='GET',body=None):
 r=urllib.request.Request(BASE+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'} if body is not None else {})
 start=time.monotonic()
 try:
  with urllib.request.urlopen(r,timeout=180) as a:return a.status,a.headers.get_content_type(),a.read(),round((time.monotonic()-start)*1000,3)
 except urllib.error.HTTPError as e:return e.code,e.headers.get_content_type(),e.read(),round((time.monotonic()-start)*1000,3)
def js(path,method='GET',body=None):
 code,_,raw,_=request(path,method,body)
 if code!=200 and not 200<=code<300:
  try:e=json.loads(raw)
  except ValueError:e={}
  print('BENCH_API_FAILURE',MODE,ROUND,PHASE,path,code,{k:e.get(k) for k in ('code','stage','layer_id','retryable')},flush=True);raise AssertionError((path,code))
 return json.loads(raw)
def sql(q,seconds=25):
 proc=subprocess.run(['docker','compose','exec','-T','db','psql','-XqAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','regional','-c',q],capture_output=True,text=True,timeout=seconds+8)
 assert proc.returncode==0,'benchmark counters/source SQL failed'
 return proc.stdout.strip()
def counts():
 q="""SELECT json_build_object('mvt',coalesce(sum(calls) FILTER(WHERE query ILIKE '%ST_AsMVT(%'),0),'direct',coalesce(sum(calls) FILTER(WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT ILIKE '%ST_AsMVT%'),0)) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='region_reader')"""
 return json.loads(sql(q))
def resources(service):
 # CPU time: all processes in service cgroup. RSS sum is instantaneous,
 # includes any permitted process and shared pages; memory.current/peak are
 # cgroup memory, not process RSS. Missing metrics are not fabricated.
 script="""awk '$1=="usage_usec" {print "cpu_us=" $2}' /sys/fs/cgroup/cpu.stat 2>/dev/null || true
 for n in current peak; do if [ -r /sys/fs/cgroup/memory.$n ]; then printf "cgroup_%s=" "$n"; cat /sys/fs/cgroup/memory.$n; fi; done
 awk '/^VmRSS:/ {s+=$2} END {print "rss_bytes=" s*1024}' /proc/[0-9]*/status 2>/dev/null || true"""
 proc=subprocess.run(['docker','compose','exec','-T',service,'sh','-c',script],capture_output=True,text=True,timeout=10)
 if proc.returncode!=0:return {}
 out={}
 for line in proc.stdout.splitlines():
  if '=' in line:
   k,v=line.split('=',1)
   try:out[k]=int(float(v))
   except ValueError:pass
 return out
def metrics():return {'renderer':resources('renderer'),'postgres':resources('db')}
def disk(map_name):
 root=CACHE/'cache'/map_name;data=[];proof=[]
 for p in root.rglob('*'):
  if not p.is_file():continue
  q=p.stat();entry=(q.st_size,q.st_blocks*512)
  (proof if p.name.endswith('.rms-proof.json') else data).append(entry)
 return {'data_files':len(data),'proof_files':len(proof),'logical_data_bytes':sum(v[0] for v in data),'logical_proof_bytes':sum(v[0] for v in proof),'physical_data_bytes':sum(v[1] for v in data),'physical_proof_bytes':sum(v[1] for v in proof),'logical_total_bytes':sum(v[0] for v in data+proof),'physical_total_bytes':sum(v[1] for v in data+proof)}
def context():
 health=js(PREFIX+'/healthz');assert not health['disk_tile_cache']['enabled'],'benchmark must not hit final PNG cache'
 saved=js(PREFIX);status=js(PREFIX+'/tegola/status');assert status['selected'] and status['available'] and status['maplibre_unsupported'] is False
 export=CACHE/'export'/'example-tegola-base'/status['map']
 manifest=json.loads((export/'export.json').read_text());source=manifest['source_manifest']
 bindings=json.loads((export/'bindings'/(saved['revision']+'.json')).read_text())['leaves']
 draft=saved['active'];assert len(draft['nodes'])==24 and len(bindings)==24
 if MODE=='aggregate':
  assert source.get('cache_layout') is None and len(source['layers'])==5,(source.get('cache_layout'),len(source['layers']))
  tile_root=CACHE/'cache'/status['map']
  assert all(len(p.relative_to(tile_root).parts)==3 and p.relative_to(tile_root).parts[0].isdigit() for p in tile_root.rglob('*') if p.is_file()),'unexpected persistent group shard or duplicate layout'
 elif MODE=='group':assert source.get('cache_layout')=='group_shards_v1' and len(source['layers'])<24
 else:assert source.get('cache_layout')=='group_shards_v1' and len(source['layers'])==24 and len({v['source_layer'] for v in bindings.values()})==24
 return {'saved':saved,'status':status,'source':source,'bindings':bindings,'nodes':{n['id']:n for n in draft['nodes']}}
def active(ctx,z):return {id:n for id,n in ctx['nodes'].items() if n['min_zoom']<=z<=n['max_zoom']}
def varint(buf,i):
 v=0
 for shift in range(0,70,7):
  assert i<len(buf);b=buf[i];i+=1;v|=(b&127)<<shift
  if b<128:return v,i
 raise AssertionError('oversized protobuf varint')
def fields(buf):
 i=0
 while i<len(buf):
  key,i=varint(buf,i);field=key>>3;wire=key&7;assert field
  if wire==0:v,i=varint(buf,i)
  else:
   if wire==2:size,i=varint(buf,i)
   else:assert wire in (1,5);size=8 if wire==1 else 4
   assert size<=len(buf)-i;v=buf[i:i+size];i+=size
  yield field,wire,v
def packed(buf):
 out=[];i=0
 while i<len(buf):v,i=varint(buf,i);out.append(v)
 return out
def parse(raw):
 if raw.startswith(b'\x1f\x8b'):
  with gzip.GzipFile(fileobj=io.BytesIO(raw)) as stream:raw=stream.read(8*1024*1024+1)
 assert len(raw)<=8*1024*1024
 layers={}
 for f,w,l in fields(raw):
  assert (f,w)==(3,2);parts=list(fields(l));name=[v.decode() for n,_,v in parts if n==1][0];assert name not in layers
  keys=[v.decode() for n,_,v in parts if n==3];vals=[v for n,_,v in parts if n==4];features=[]
  for n,_,feature in parts:
   if n!=2:continue
   tags=[];geometry=[];types=[]
   for n,w,v in fields(feature):
    if n==1:raise AssertionError('unexpected public feature id')
    if n==2:tags.extend(packed(v) if w==2 else [v])
    if n==3:types.append(v)
    if n==4:geometry.extend(packed(v) if w==2 else [v])
   assert len(tags)%2==0 and len(types)==1
   props={}
   for i in range(0,len(tags),2):
    k=keys[tags[i]];assert k not in props;props[k]=vals[tags[i+1]]
   features.append((types[0],tuple(geometry),props))
  layers[name]=features
 return layers,len(raw)
def member_value(raw):
 values=list(fields(raw));assert len(values)==1 and values[0][:2]==(1,2);return values[0][2].decode()
def sig_features(features,member):
 out=collections.Counter()
 for typ,geom,props in features:
  if member is not None:
   m=member_value(props['__rms_members'])
   if member not in m.strip('|').split('|'):continue
  # The transport membership token is not an authored logical attribute.
  out[(typ,geom,tuple(sorted((k,base64.b64encode(v).decode()) for k,v in props.items() if k!='__rms_members')))]+=1
 # Preserve duplicates; compare canonical logical geometry and typed values,
 # never compressed ordering/dictionary ordering between physical layouts.
 canonical=sorted((typ,list(geom),list(props),n) for (typ,geom,props),n in out.items())
 return {'rows':sum(out.values()),'sha256':hashlib.sha256(json.dumps(canonical,separators=(',',':'),ensure_ascii=False).encode()).hexdigest()}
def pbf_signature(ctx,raw,z):
 layers,expanded=parse(raw);logical={}
 for leaf in active(ctx,z):
  b=ctx['bindings'][leaf];logical[leaf]=sig_features(layers.get(b['source_layer'],[]),b.get('member'))
 return {'logical':logical,'physical_rows':sum(map(len,layers.values())),'logical_rows':sum(v['rows'] for v in logical.values()),'expanded_bytes':expanded,'compressed_bytes':len(raw)}
def png_signature(raw):
 p=Image.open(io.BytesIO(raw)).convert('RGBA');assert p.size==(256,256);return hashlib.sha256(p.tobytes()).hexdigest()
def url(ctx,kind,tile,selection):
 z,x,y=tile;s=ctx['status'];revision=ctx['saved']['revision']
 if kind=='pbf':return PREFIX+f'/tegola/tiles/{z}/{x}/{y}.pbf?'+urllib.parse.urlencode({'map':s['map'],'rev':revision})
 ids=','.join(ctx['nodes']) if selection=='all' else selection
 return PREFIX+f'/composite/{z}/{x}/{y}.png?'+urllib.parse.urlencode({'layers':ids,'renderer':'cpu'})
def percentile(v,p):return sorted(v)[max(0,math.ceil(p*len(v))-1)]
def delta_resources(before,after):
 return {name:{'cpu_delta_us':after[name].get('cpu_us',0)-before[name].get('cpu_us',0) if 'cpu_us' in before[name] and 'cpu_us' in after[name] else None,'rss_before_bytes':before[name].get('rss_bytes'),'rss_after_bytes':after[name].get('rss_bytes'),'cgroup_memory_before':before[name].get('cgroup_current'),'cgroup_memory_after':after[name].get('cgroup_current'),'cgroup_peak_after':after[name].get('cgroup_peak')} for name in before}
def itemkey(kind,tile,selection):return f'{kind}:{tile[0]}/{tile[1]}/{tile[2]}:{selection}'
records=[];signatures={};selectors={}
def cohort(ctx,label,kind,addresses,selection,expect_warm=False):
 before=counts();resources0=metrics();barrier=threading.Barrier(len(addresses));start=time.monotonic()
 def work(tile):
  barrier.wait(timeout=15);return tile,request(url(ctx,kind,tile,selection))
 with concurrent.futures.ThreadPoolExecutor(max_workers=len(addresses)) as pool:out=list(pool.map(work,addresses))
 wall=(time.monotonic()-start)*1000;resources1=metrics();after=counts()
 lat=[r[1][3] for r in out];statuses=collections.Counter(r[1][0] for r in out)
 row={'mode':MODE,'round':ROUND,'phase':PHASE,'label':label,'kind':kind,'selection':selection,'clients':len(addresses),'unique_keys':len(set(addresses)),'sql_mvt':after['mvt']-before['mvt'],'sql_direct':after['direct']-before['direct'],'p50_ms':round(percentile(lat,.5),3),'p95_ms':round(percentile(lat,.95),3),'max_ms':round(max(lat),3),'wall_ms':round(wall,3),'tiles_per_second':round(len(addresses)*1000/wall,2),'statuses':dict(statuses),'resources':delta_resources(resources0,resources1)}
 records.append(row);print('CACHE_LAYOUT_COHORT',json.dumps(row,separators=(',',':')),flush=True)
 assert statuses=={200:len(addresses)},(MODE,label,statuses)
 assert row['sql_direct']==0 and (not expect_warm or row['sql_mvt']==0),(MODE,label,row)
 if not expect_warm:assert row['sql_mvt']==row['unique_keys'],(MODE,label,'cold build must issue exactly one MVT SQL per key',row)
 same={}
 for tile,(code,ctype,raw,ms) in out:
  key=itemkey(kind,tile,selection)
  if kind=='pbf':assert ctype=='application/vnd.mapbox-vector-tile';sig=pbf_signature(ctx,raw,tile[0])
  else:assert ctype=='image/png';sig={'rgba':png_signature(raw),'compressed_bytes':len(raw)}
  h=hashlib.sha256(raw).hexdigest()
  if key in same:assert same[key]==h,(MODE,label,key,'duplicate bytes differ')
  same[key]=h
  if key in signatures:assert signatures[key]==sig,(MODE,label,key,'same-mode semantic/byte mismatch')
  signatures[key]=sig
 return signatures[itemkey(kind,addresses[0],selection)]
def matrix(ctx):
 for z,x,y in A:
  a=(z,x,y);b=(z,x+1,y);c=(z,x,y+1);mixed_keys=[(z,x+2,y),(z,x+2,y+1),(z,x+1,y+1)];mixed=[mixed_keys[i%3] for i in range(8)];cold_all=(z,x+3,y);cold_all8=(z,x+3,y+1)
  if PHASE=='initial':
   p=cohort(ctx,f'z{z}-pbf-cold-1','pbf',[a],'all')
   eligible=[(v['rows'],id) for id,v in p['logical'].items() if v['rows']>0];assert eligible,(z,'no real visible source')
   selected=max(eligible)[1];selectors[str(z)]=selected
   cohort(ctx,f'z{z}-pbf-warm-1','pbf',[a],'all',True)
   cohort(ctx,f'z{z}-png-all-vector-warm-1','png',[a],'all',True)
   cohort(ctx,f'z{z}-png-all-repeat-1','png',[a],'all',True)
   cohort(ctx,f'z{z}-png-selective-warm-1','png',[a],selected,True)
   cohort(ctx,f'z{z}-png-selective-cold-1','png',[b],selected)
   cohort(ctx,f'z{z}-png-selective-repeat-1','png',[b],selected,True)
   cohort(ctx,f'z{z}-png-all-cold-1','png',[cold_all],'all')
   cohort(ctx,f'z{z}-png-all-cold-repeat-1','png',[cold_all],'all',True)
   cohort(ctx,f'z{z}-png-all-same-cold-8','png',[cold_all8]*8,'all')
   cohort(ctx,f'z{z}-png-all-same-cold-repeat-8','png',[cold_all8]*8,'all',True)
   cohort(ctx,f'z{z}-pbf-same-cold-8','pbf',[c]*8,'all')
   cohort(ctx,f'z{z}-pbf-same-warm-8','pbf',[c]*8,'all',True)
   cohort(ctx,f'z{z}-png-all-warm-8','png',[c]*8,'all',True)
   cohort(ctx,f'z{z}-png-selective-warm-8','png',[c]*8,selected,True)
   cohort(ctx,f'z{z}-pbf-mixed-cold-8','pbf',mixed,'all')
   cohort(ctx,f'z{z}-pbf-mixed-warm-8','pbf',mixed,'all',True)
   cohort(ctx,f'z{z}-png-mixed-all-warm-8','png',mixed,'all',True)
   cohort(ctx,f'z{z}-png-mixed-selective-warm-8','png',mixed,selected,True)
  else:
   selected=selectors[str(z)]
   cohort(ctx,f'z{z}-pbf-restart-1','pbf',[a],'all',True)
   cohort(ctx,f'z{z}-png-all-restart-1','png',[a],'all',True)
   cohort(ctx,f'z{z}-png-selective-restart-1','png',[a],selected,True)
   cohort(ctx,f'z{z}-png-cold-all-restart-1','png',[cold_all],'all',True)
   cohort(ctx,f'z{z}-png-cold-all-restart-8','png',[cold_all8]*8,'all',True)
   cohort(ctx,f'z{z}-pbf-mixed-restart-8','pbf',mixed,'all',True)
   cohort(ctx,f'z{z}-png-mixed-all-restart-8','png',mixed,'all',True)
   cohort(ctx,f'z{z}-png-mixed-selective-restart-8','png',mixed,selected,True)
def independent(ctx,initial):
 # Compare per-logical-leaf fresh direct PostGIS MVT against stored physical
 # per-layer results, not just cross-mode agreement. Only the chosen public
 # source fixture; no DSN/SQL text in artifact.
 groups={g['name']:g for g in ctx['source']['layers']};results=[]
 for tile in A:
  z,x,y=tile;env=f'ST_TileEnvelope({z},{x},{y})';px=40075016.685578488/(256*2**z)
  expected=initial['signatures'][itemkey('pbf',tile,'all')]['logical']
  for leaf in active(ctx,z):
   name=ctx['bindings'][leaf]['source_layer'];g=groups[name];q=g['sql']
   for a,b in [('!Z!',str(z)),('!X!',str(x)),('!Y!',str(y)),('!BBOX!',env),('!PIXEL_WIDTH!',str(px)),('!PIXEL_HEIGHT!',str(px))]:q=q.replace(a,b)
   assert not re.search(r'![A-Z_]+!',q) and re.fullmatch(r'l_[0-9a-f]+',name)
   read=f"BEGIN READ ONLY; SET LOCAL ROLE region_reader; SET LOCAL statement_timeout='10000ms'; WITH q AS ({q}),b AS (SELECT ST_AsMVT(q,'{name}',4096,'geom',NULL) AS tile FROM q) SELECT CASE WHEN octet_length(tile)<=8388608 THEN encode(tile,'base64') END FROM b; ROLLBACK"
   raw=base64.b64decode(sql(read));decoded,_=parse(raw);got=sig_features(decoded.get(name,[]),ctx['bindings'][leaf].get('member'))
   assert got==expected[leaf],(tile,leaf,got,expected[leaf]);results.append({'tile':tile,'leaf':leaf,**got})
 (OUT/'independent-per-leaf-oracle.json').write_text(json.dumps(results,indent=2));print('CACHE_LAYOUT_INDEPENDENT_LEAF_ORACLE_PASS',len(results),flush=True)
def mutations(ctx,initial):
 z,x,y=A[0];tile=(z,x,y);selected=selectors[str(z)];before=counts()
 draft=json.loads(json.dumps(ctx['saved']['active']));node=next(n for n in draft['nodes'] if n['id']==selected)
 style=node['style'];changed=False
 for field in ('fill','stroke','point'):
  if style.get(field,[0,0,0,0])[3]>0:
   style[field]=[0.91,0.07,0.74,1.0];changed=True;break
 assert changed
 saved=js(PREFIX,'PUT',draft);paint=context();assert paint['status']['map']==ctx['status']['map'] and saved['revision']!=ctx['saved']['revision']
 p=cohort(paint,'paint-only-pbf','pbf',[tile],'all',True);assert p['logical']==initial['signatures'][itemkey('pbf',tile,'all')]['logical']
 png=cohort(paint,'paint-only-selective-png','png',[tile],selected,True);assert png['rgba']!=initial['signatures'][itemkey('png',tile,selected)]['rgba']
 assert counts()==before
 # New predicate intentionally matches no public source row. It changes the
 # source contract, not just paint. Confirm new generation and no stale rows.
 next(n for n in draft['nodes'] if n['id']==selected)['filter']={'op':'eq','column':'category','value':'__rms_bench_no_category__'}
 saved2=js(PREFIX,'PUT',draft);rev=saved2['revision']
 plan=js(PREFIX+'/tegola/prepare','POST',{'revision':rev,'cache_maxzoom':22});assert plan['compile_ready']
 act=js(PREFIX+'/tegola/activate','POST',{'revision':rev,'cache_maxzoom':22,'probe':list(tile),'allow_quantized_preview':True})
 new=context();assert act['active'] and new['status']['map']!=ctx['status']['map'] and counts()['mvt']>before['mvt']
 # New generation request must use new data predicate; preserve all other
 # authored logical leaves and never silently resurrect the old group.
 signatures.clear();raw=cohort(new,'filter-invalidated-pbf','pbf',[tile],'all',True);old=p['logical'];assert raw['logical'][selected]['rows']==0 and old[selected]['rows']>0
 assert {k:v for k,v in raw['logical'].items() if k!=selected}=={k:v for k,v in old.items() if k!=selected}
 return {'paint_map':paint['status']['map'],'filter_map':new['status']['map'],'paint_sql':0,'filter_runtime_mvt':counts()['mvt']-before['mvt'],'filter_disk':disk(new['status']['map'])}
LEGACY='/api/projects/legacy-standard-group'
LEGACY_TILE=(9,321,187)
def legacy_context():
 saved=js(LEGACY);status=js(LEGACY+'/tegola/status')
 assert status['selected'] and status['available'] and status['maplibre_unsupported'] is False
 export=CACHE/'export'/'legacy-standard-group'/status['map']
 source=json.loads((export/'export.json').read_text())['source_manifest']
 assert source['cache_layout']=='group_shards_v1' and len(source['layers'])==5
 bindings=json.loads((export/'bindings'/(saved['revision']+'.json')).read_text())['leaves']
 return {'saved':saved,'status':status,'source':source,'bindings':bindings,'nodes':{n['id']:n for n in saved['active']['nodes']}}
def legacy_render(ctx,selection):
 z,x,y=LEGACY_TILE;query=urllib.parse.urlencode({'layers':selection,'renderer':'cpu'})
 status,ctype,raw,_=request(LEGACY+f'/composite/{z}/{x}/{y}.png?'+query)
 assert status==200 and ctype=='image/png';return png_signature(raw)
def legacy_pbf(ctx):
 z,x,y=LEGACY_TILE;query=urllib.parse.urlencode({'map':ctx['status']['map'],'rev':ctx['saved']['revision']})
 status,ctype,raw,_=request(LEGACY+f'/tegola/tiles/{z}/{x}/{y}.pbf?'+query)
 assert status==200 and ctype=='application/vnd.mapbox-vector-tile'
 return pbf_signature(ctx,raw,z)
def legacy_files(map_name):
 root=CACHE/'cache'/map_name
 return {str(p.relative_to(root)):hashlib.sha256(p.read_bytes()).hexdigest() for p in root.rglob('*') if p.is_file()}
def legacy_prepare(ctx):
 # Explicit operator 1 creates a legacy standard-group generation. Under
 # the new unset/default process this same active project must keep its
 # existing immutable selected source layout, including paint-only rebind.
 draft=json.loads(json.dumps(ctx['saved']['active']))
 js(LEGACY,'POST',{'title':'Legacy standard groups','clone_configured':False})
 saved=js(LEGACY,'PUT',draft);rev=saved['revision']
 plan=js(LEGACY+'/tegola/prepare','POST',{'revision':rev,'cache_maxzoom':22})
 assert plan['compile_ready'] and plan['maplibre_style_compatible'] and plan['query_groups']==5,plan
 before=counts();act=js(LEGACY+'/tegola/activate','POST',{'revision':rev,'cache_maxzoom':22,'probe':list(LEGACY_TILE),'allow_quantized_preview':True})
 assert act['active'] and counts()=={'mvt':before['mvt']+1,'direct':before['direct']}
 leg=legacy_context();assert leg['status']['map']==plan['map']
 before=counts();pbf=legacy_pbf(leg);after=counts()
 assert after['mvt']-before['mvt'] in (0,1) and after['direct']==before['direct']
 selected=max((v['rows'],id) for id,v in pbf['logical'].items())[1]
 assert pbf['logical'][selected]['rows']>0
 png=legacy_render(leg,selected);assert legacy_pbf(leg)==pbf and counts()==after
 files=legacy_files(plan['map']);assert files and all(len(k.split('/'))==4 for k in files),'legacy layout persisted unexpected aggregate'
 export=CACHE/'export'/'legacy-standard-group'/plan['map']
 proof={'map':plan['map'],'revision':rev,'pbf':pbf,'png':png,'selection':selected,'files':files,'manifest_sha256':hashlib.sha256((export/'export.json').read_bytes()).hexdigest()}
 (OUT/'legacy-group.json').write_text(json.dumps(proof,indent=2));print('AUTO_DEFAULT_LEGACY_GROUP_READY',plan['map'],'activation SQL1, first public PBF missing-group SQL',after['mvt']-before['mvt'],'group files',len(files),flush=True)
def legacy_rebind():
 old=json.loads((OUT/'legacy-group.json').read_text());leg=legacy_context()
 assert leg['status']['map']==old['map'] and leg['saved']['revision']==old['revision']
 before=counts();assert legacy_pbf(leg)==old['pbf'] and legacy_render(leg,old['selection'])==old['png']
 draft=json.loads(json.dumps(leg['saved']['active']));node=next(n for n in draft['nodes'] if n['id']==old['selection'])
 changed=False
 for field in ('fill','stroke','point'):
  if node['style'].get(field,[0,0,0,0])[3]>0:
   node['style'][field]=[0.91,0.07,0.74,1.0];changed=True;break
 assert changed
 saved=js(LEGACY,'PUT',draft);paint=legacy_context()
 assert saved['revision']!=old['revision'] and paint['status']['map']==old['map']
 assert legacy_pbf(paint)['logical']==old['pbf']['logical'] and legacy_render(paint,old['selection'])!=old['png']
 export=CACHE/'export'/'legacy-standard-group'/old['map']
 assert hashlib.sha256((export/'export.json').read_bytes()).hexdigest()==old['manifest_sha256']
 assert legacy_files(old['map'])==old['files'] and counts()==before
 print('AUTO_DEFAULT_LEGACY_GROUP_REBIND_PASS immutable selected group map, all proof bytes unchanged, paint updated, SQL0',flush=True)
ctx=context()
initial_file=OUT/'initial.json'
if PHASE=='initial':
 assert js('/api/projects')['default_project']=='example-tegola-base'
 snapshot={'before':disk(ctx['status']['map']),'source_groups':len(ctx['source']['layers']),'source_contracts':[{'name':g['name'],'sha256':hashlib.sha256(json.dumps(g,sort_keys=True,separators=(',',':'),ensure_ascii=False).encode()).hexdigest()} for g in ctx['source']['layers']]}
 matrix(ctx);snapshot['after']=disk(ctx['status']['map'])
 output={'mode':MODE,'round':ROUND,'phase':PHASE,'map':ctx['status']['map'],'selectors':selectors,'signatures':signatures,'records':records,'disk':snapshot}
 initial_file.write_text(json.dumps(output,indent=2))
elif PHASE=='restart':
 initial=json.loads(initial_file.read_text());selectors.update(initial['selectors']);assert ctx['status']['map']==initial['map']
 matrix(ctx)
 for k,v in signatures.items():assert initial['signatures'][k]==v,(MODE,k,'restart differs')
 assert disk(ctx['status']['map'])==initial['disk']['after'],'restart grew vector store'
 (OUT/'restart.json').write_text(json.dumps({'mode':MODE,'round':ROUND,'phase':PHASE,'signatures':signatures,'records':records,'disk':disk(ctx['status']['map'])},indent=2))
 if MODE=='aggregate' and ROUND=='1':independent(ctx,initial)
elif PHASE=='legacy-prepare':
 legacy_prepare(ctx)
elif PHASE=='legacy-rebind':
 legacy_rebind()
elif PHASE=='control':
 # Same DB, same immutable saved project/revision, ordinary explicit
 # aggregate mode (operator 0), not another import/generation. Fetch only
 # the compile plan, do not activate or create an alternative tile store.
 initial=json.loads(initial_file.read_text());assert ctx['status']['map']==initial['map']
 export=CACHE/'export'/'example-tegola-base'/ctx['status']['map']
 manifest_before=(export/'export.json').read_bytes()
 disk_before=disk(ctx['status']['map']);sql_before=counts()
 plan=js(PREFIX+'/tegola/prepare','POST',{'revision':ctx['saved']['revision'],'cache_maxzoom':22})
 assert plan['compile_ready'] and plan['maplibre_style_compatible'] and plan['query_groups']==5,plan
 assert plan['map']==initial['map'],(plan['map'],initial['map'],'auto vs explicit aggregate source contract mismatch')
 assert (export/'export.json').read_bytes()==manifest_before,'same-import immutable source manifest changed'
 assert disk(ctx['status']['map'])==disk_before==initial['disk']['after'] and counts()==sql_before
 control={'map':plan['map'],'source_contracts':initial['disk']['source_contracts'],'manifest_sha256':hashlib.sha256(manifest_before).hexdigest(),'sql_mvt':0,'sql_direct':0,'disk':disk_before}
 (OUT/'control.json').write_text(json.dumps(control,indent=2));print('AUTO_AGGREGATE_SAME_IMPORT_EXPLICIT0_PASS',json.dumps(control),flush=True)
elif PHASE=='mutation':
 initial=json.loads(initial_file.read_text());selectors.update(initial['selectors']);mutation=mutations(ctx,initial)
 (OUT/'mutation.json').write_text(json.dumps({'mode':MODE,'round':ROUND,'phase':PHASE,'records':records,'mutation':mutation},indent=2))
else:raise AssertionError(PHASE)
print('CACHE_LAYOUT_PHASE_PASS',MODE,ROUND,PHASE,flush=True)
