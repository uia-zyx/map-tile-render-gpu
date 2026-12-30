"""Actual public OSM/PostGIS adaptive original-page packing experiment.
One parent SQL per case, same original WKB and typed properties, no clipping.
No production default or hard admission limit changes.
"""
import base64,collections,concurrent.futures,gzip,hashlib,io,json,math,os,pathlib,re,struct,subprocess,sys,threading,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
BASE=sys.argv[1].rstrip('/');OUT=pathlib.Path(sys.argv[2]).resolve();MODE=sys.argv[3];PHASE=sys.argv[4]
OUT.mkdir(parents=True,exist_ok=True)
WORLD=20037508.342789244
GEN=pathlib.Path('store/generations/active').read_text().strip();assert re.fullmatch('[0-9a-f]{16}',GEN)
SCHEMA='map_region_'+GEN
CACHE=pathlib.Path(os.environ.get('MAP_CACHE_HOST_DIR','store/cache'))/'tegola'
CASES=pathlib.Path(os.environ['RMS_ADAPTIVE_CASES'])
def get(host,path,method='GET',body=None):
 r=urllib.request.Request(host+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'} if body is not None else {})
 try:
  with urllib.request.urlopen(r,timeout=120) as a:return a.status,a.read()
 except urllib.error.HTTPError as e:return e.code,e.read()
def js(host,path,method='GET',body=None):
 code,raw=get(host,path,method,body)
 if not 200<=code<300:
  try:error=json.loads(raw)
  except ValueError:error={}
  print('CAUCASUS_ORIGINAL_HTTP_FAILURE',path,code,{k:error.get(k) for k in ('code','stage','layer_id','retryable','error')},flush=True)
  raise AssertionError((path,code))
 return json.loads(raw)
def sql(q,timeout=35):
 proc=subprocess.run(['docker','compose','exec','-T','db','psql','-XqAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','regional','-c',q],capture_output=True,text=True,timeout=timeout)
 if proc.returncode!=0:raise RuntimeError('read-only public source query failed: '+('timeout' if 'statement timeout' in proc.stderr.lower() else 'database'))
 return proc.stdout.strip()
def ro(q,seconds=25):return sql(f"BEGIN READ ONLY; SET LOCAL ROLE region_reader; SET LOCAL statement_timeout='{seconds}s'; "+q+"; ROLLBACK",seconds+8)
def counts():
 q="""SELECT json_build_object('mvt',coalesce(sum(calls) FILTER(WHERE (query ILIKE '%ST_AsMVT(%' OR query ILIKE '%rms_go_spatial_v1%' OR query ILIKE '%rms_go_spatial_xyz_v1%' OR query ILIKE '%rms_go_spatial_xyz_auto_v1%' OR query ILIKE '%rms_go_spatial_xyz_hybrid_v1%')),0),'direct',coalesce(sum(calls) FILTER(WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT ILIKE '%ST_AsMVT%'),0)) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='region_reader')"""
 return json.loads(sql(q))
def quoted(v):return "'"+str(v).replace("'","''")+"'"
def frame(tile):
 z,x,y=tile;return f"ST_Expand(ST_TileEnvelope({z},{x},{y}),{2*WORLD/(256*2**z)}*64)"

def varint(buf,offset):
 value=0
 for shift in range(0,70,7):
  assert offset<len(buf);b=buf[offset];offset+=1;value|=(b&127)<<shift
  if b<128:return value,offset
 raise AssertionError('oversized protobuf varint')
def fields(buf):
 i=0
 while i<len(buf):
  key,i=varint(buf,i);field=key>>3;wire=key&7;assert field
  if wire==0:value,i=varint(buf,i)
  else:
   if wire==2:size,i=varint(buf,i)
   else:assert wire in (1,5);size=8 if wire==1 else 4
   assert size<=len(buf)-i;value=buf[i:i+size];i+=size
  yield field,wire,value
def packed(buf):
 values=[];i=0
 while i<len(buf):v,i=varint(buf,i);values.append(v)
 return values
def scalar(value):
 parts=list(fields(value));assert len(parts)==1
 f,w,v=parts[0]
 if f==1:return v.decode()
 if f==2:return struct.unpack('<f',v)[0]
 if f==3:return struct.unpack('<d',v)[0]
 if f==4:return v if v<2**63 else v-2**64
 if f==5:return v
 if f==6:return (v>>1)^-(v&1)
 if f==7:return bool(v)
 raise AssertionError('invalid MVT value')
def original_packets(raw):
 with gzip.GzipFile(fileobj=io.BytesIO(raw)) as stream:body=stream.read(8*1024*1024+1)
 assert len(body)<=8*1024*1024
 packet_groups={}
 for f,w,layer in fields(body):
  assert (f,w)==(3,2);parts=list(fields(layer));name=[v.decode() for n,_,v in parts if n==1][0]
  keys=[v.decode() for n,_,v in parts if n==3];vals=[scalar(v) for n,_,v in parts if n==4];rows={}
  for n,_,feature in parts:
   if n!=2:continue
   tags=[]
   for n,w,v in fields(feature):
    if n==2:tags.extend(packed(v) if w==2 else [v])
   assert len(tags)%2==0;props={}
   for i in range(0,len(tags),2):
    k=keys[tags[i]];assert k not in props;props[k]=vals[tags[i+1]]
   encoded=props.pop('__rms_full_geometry');assert encoded.startswith('rmsw1:')
   data=base64.b64decode(encoded[6:],validate=True);assert 60<len(data)<=1460
   key=data[:16].hex();seq,total,size=struct.unpack('>III',data[16:28]);digest=data[28:60].hex();chunk=data[60:]
   assert 0<=seq<total and 0<size<=2097152 and total==(size+1399)//1400
   entry=rows.setdefault(key,{'sha256':digest,'bytes':size,'total':total,'parts':{},'props':None})
   assert (entry['sha256'],entry['bytes'],entry['total'])==(digest,size,total) and seq not in entry['parts']
   entry['parts'][seq]=chunk
   if seq==0:assert entry['props'] is None;entry['props']=props
   else:assert not props
  result={}
  for key,entry in rows.items():
   assert len(entry['parts'])==entry['total'] and entry['props'] is not None
   wkb=b''.join(entry['parts'][i] for i in range(entry['total']));assert len(wkb)==entry['bytes'] and hashlib.sha256(wkb).hexdigest()==entry['sha256']
   result[key]={'sha256':entry['sha256'],'bytes':entry['bytes'],'name':entry['props'].get('name'),'label_priority':entry['props'].get('label_priority')}
  packet_groups[name]=result
 return packet_groups

def tile_for(lon,lat,z):
 n=2**z;return (z,int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n))
def lonlat_bounds(tile,pad):
 z,x,y=tile;n=2**z;a=pad/256
 lon=lambda v:v/n*360-180
 lat=lambda v:math.degrees(math.atan(math.sinh(math.pi*(1-2*v/n))))
 return (lon(x-a),lat(y+1+a),lon(x+1+a),lat(y-a))
def percentile(values,p):return sorted(values)[max(0,math.ceil(p*len(values))-1)]
def choose_cases():
 # Bounded deterministic candidate windows from the same public geographic
 # region. Pick actual rows/weights, not a synthetic density multiplier.
 cities=[(47.5047,42.9831),(45.698,43.317),(44.682,43.024),(43.607,43.48),(42.72,43.9),(41.97,45.04)]
 dense=set();sparse=set();coarse=set()
 for lon,lat in cities:
  z,x,y=tile_for(lon,lat,14)
  for dx in range(-3,4):
   for dy in range(-3,4):dense.add((z,x+dx,y+dy))
 for dx in range(-2,3):
  for dy in range(-2,3):sparse.add((12,10273//4+dx,6004//4+dy))
 for dx in range(-3,4):
  for dy in range(-3,4):coarse.add((11,10273//8+dx,6004//8+dy))
 candidates=sorted(sparse|dense|coarse);vals=','.join(f'({z},{x},{y})' for z,x,y in candidates)
 records=[]
 for table in ('planet_osm_line','planet_osm_polygon'):
  q=f"""WITH c(z,x,y) AS(VALUES {vals}), b AS(SELECT c.*,ST_TileEnvelope(z,x,y) tile FROM c), frames AS(SELECT b.*,ST_Expand(tile,(ST_XMax(tile)-ST_XMin(tile))*64.0/256.0) frame FROM b)
 SELECT json_agg(json_build_object('z',z,'x',x,'y',y,'rows',s.rows,'wkb_bytes',s.wkb,'max_wkb',s.maxw,'vertices',s.vertices,'weight',s.weight,'center_rows',s.center_rows))
 FROM frames f CROSS JOIN LATERAL (
 SELECT count(*) rows,coalesce(sum(n),0) wkb,coalesce(max(n),0) maxw,coalesce(sum(v),0) vertices,coalesce(sum(2*n+256*((n+1399)/1400)+512+2*octet_length(coalesce(name,''))+128),0) weight,
 count(*) FILTER(WHERE center_hit) center_rows
 FROM (SELECT octet_length(ST_AsBinary(ST_Transform(way,4326),'NDR')) n, ST_NPoints(way) v,name,
 way&&ST_TileEnvelope(f.z+3,f.x*8+3,f.y*8+3) AND ST_Intersects(way,ST_TileEnvelope(f.z+3,f.x*8+3,f.y*8+3)) center_hit
 FROM {SCHEMA}.{table} WHERE way&&f.frame AND ST_Intersects(way,f.frame)) q) s"""
  rows=json.loads(ro(q,65));records.extend(dict(row,table=table) for row in rows)
 (OUT/'actual-density-candidates.json').write_text(json.dumps(records,indent=2))
 sparse_rows=[r for r in records if r['z']==12 and r['rows']>0 and r['center_rows']>0 and r['weight']<=900000 and r['vertices']<=65536 and r['rows']<=2048 and r['max_wkb']<=1048576]
 dense_rows=[r for r in records if r['z']==14 and r['rows']>0 and 1048576<r['weight']<=12*1024*1024 and r['max_wkb']<=1048576 and r['rows']<=30000]
 assert sparse_rows and dense_rows,('actual source has no suitable bounded sparse/dense pair',len(sparse_rows),len(dense_rows))
 a=min(sparse_rows,key=lambda r:r['weight'])
 coarse_rows=[r for r in records if r['z']==11 and r['rows']>0 and r['center_rows']>0 and r['weight']<=900000 and r['vertices']<=65536 and r['rows']<=2048 and r['max_wkb']<=1048576]
 assert coarse_rows,'actual bounded coarse fallback fixture missing'
 coarse_case=min(coarse_rows,key=lambda r:r['weight'])
 sparse14=[r for r in records if r['z']==14 and r['rows']>0 and r['center_rows']>0 and r['weight']<=900000 and r['vertices']<=65536 and r['rows']<=2048 and r['max_wkb']<=1048576]
 pairs=[(d,r) for d in dense_rows for r in sparse14 if d['table']==r['table'] and abs(d['x']-r['x'])+abs(d['y']-r['y'])==1]
 assert pairs,'actual adjacent sparse/dense z14 pair unavailable'
 b,neighbor=max(pairs,key=lambda p:(p[0]['x']==10177 and p[0]['y']==5990 and p[0]['table']=='planet_osm_polygon',min(p[0]['weight'],10000000)))
 cases=[]
 poly=next((r for r in dense_rows if r['z']==14 and r['x']==10177 and r['y']==5990 and r['table']=='planet_osm_polygon'),None);assert poly,'previous verified dense polygon case missing'
 for name,r in [('sparse-coarse',coarse_case),('sparse',a),('sparse-neighbor',neighbor),('dense',b),('dense-polygons',poly)]:
  z,x,y=r['z'],r['x'],r['y'];tile=(z,x,y)
  targets=None
  if name in ('sparse','sparse-coarse'):detail=(z+3,x*8+3,y*8+3)
  elif name.startswith('dense'):
   # Independently locate 19 distinct, actually occupied detailed children
   # of the same parent. A simple coordinate offset can leave a narrow road
   # entirely, so choose line interior midpoints/polygon interior witness.
   n=2**22;parent_frame=f'ST_TileEnvelope({z},{x},{y})'
   query=f"""WITH b AS(SELECT {parent_frame} tile),
 pieces AS(SELECT (ST_Dump(ST_Intersection(way,b.tile))).geom g FROM {SCHEMA}.{r['table']},b WHERE way&&b.tile AND ST_Intersects(way,b.tile)),
 points AS(SELECT CASE ST_GeometryType(g) WHEN 'ST_LineString' THEN ST_LineInterpolatePoint(g,0.5) WHEN 'ST_Polygon' THEN ST_PointOnSurface(g) END pt FROM pieces WHERE NOT ST_IsEmpty(g)),
 coords AS(SELECT DISTINCT floor((ST_X(pt)+{WORLD})/{2*WORLD}*{n})::bigint tx,floor(({WORLD}-ST_Y(pt))/{2*WORLD}*{n})::bigint ty FROM points WHERE pt IS NOT NULL AND NOT ST_IsEmpty(pt)),
 chosen AS(SELECT tx,ty FROM coords WHERE tx BETWEEN {x*256} AND {x*256+255} AND ty BETWEEN {y*256} AND {y*256+255} ORDER BY (tx-{x*256+128})^2+(ty-{y*256+128})^2,tx,ty LIMIT 19)
 SELECT json_agg(json_build_array(22,tx,ty) ORDER BY (tx-{x*256+128})^2+(ty-{y*256+128})^2,tx,ty) FROM chosen"""
   targets=json.loads(ro(query,65));assert targets and len(targets)==19 and len({tuple(t) for t in targets})==19,('actual occupied dense children',targets)
   detail=tuple(targets[0])
  else:
   frame_sql=f'ST_TileEnvelope({z},{x},{y})'
   raw=ro(f"""WITH b AS(SELECT {frame_sql} tile), c AS(SELECT ST_PointOnSurface(ST_Intersection(way,b.tile)) pt FROM {SCHEMA}.{r['table']},b WHERE way&&b.tile AND ST_Intersects(way,b.tile)) SELECT json_build_object('x',ST_X(pt),'y',ST_Y(pt)) FROM c,b WHERE ST_GeometryType(pt)='ST_Point' AND NOT ST_IsEmpty(pt) ORDER BY ST_Distance(pt,ST_Centroid(b.tile)) LIMIT 1""")
   p=json.loads(raw);n=2**22;detail=(22,int((p['x']+WORLD)/(2*WORLD)*n),int((WORLD-p['y'])/(2*WORLD)*n))
  assert (detail[1]>>(detail[0]-z),detail[2]>>(detail[0]-z))==(x,y)
  case={'name':name,'parent':tile,'detail':detail,**r};
  if targets is not None:case['targets']=targets
  cases.append(case)
  print('ADAPTIVE_ACTUAL_CASE',json.dumps(case),flush=True)
 CASES.parent.mkdir(parents=True,exist_ok=True);CASES.write_text(json.dumps(cases,indent=2))
def profile(case):
 blank={'fill':[0,0,0,0],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0,'generalize':False}
 z=case['detail'][0];label={'field':'name','size':14,'color':[.05,.05,.05,1],'halo':[1,1,1,1],'halo_width':1.5,'min_zoom':z,'max_zoom':22,'priority_field':'label_priority','font_family':'liberation_sans'}
 if case['table'].endswith('_line'):return {**blank,'stroke':[.15,.25,.6,1],'width':2.8,'label':{**label,'placement':'line','line_layout':'follow_curve','max_turn_deg':45,'repeat_distance':180}}
 return {**blank,'fill':[.63,.8,.58,1],'stroke':[.25,.4,.18,1],'width':1,'label':{**label,'placement':'polygon'}}
def project(case):return 'adaptive-page-'+case['name']
def oracle(case,style):
 folder=OUT/case['name'];folder.mkdir(exist_ok=True)
 z,x,y=case['parent'];b=frame((z,x,y))
 q=f"""WITH rows AS MATERIALIZED(SELECT id,way,name,label_priority,ST_AsBinary(ST_Transform(way,4326),'NDR') wkb FROM {SCHEMA}.{case['table']} WHERE way&&{b} AND ST_Intersects(way,{b}))
 SELECT json_build_object('geojson',json_build_object('type','FeatureCollection','features',coalesce(json_agg(json_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(way,4326),15)::json,'properties',json_build_object('name',name,'label_priority',label_priority)) ORDER BY ST_XMin(Box3D(way)),ST_YMin(Box3D(way)),md5(id::text)),'[]'::json)),'expected',coalesce(json_agg(json_build_object('packet_id',md5(id::text),'sha256',encode(sha256(wkb),'hex'),'bytes',octet_length(wkb),'name',name,'label_priority',label_priority) ORDER BY id),'[]'::json)) FROM rows"""
 data=json.loads(ro(q,65));assert len(data['expected'])==case['rows']
 (folder/'oracle.geojson').write_text(json.dumps(data['geojson'],separators=(',',':')))
 (folder/'expected.json').write_text(json.dumps(data['expected'],separators=(',',':')))
 conf={'renderer':'cpu','layers':[{'id':'source','title':'Source','kind':'geojson','path':'/oracle/oracle.geojson','style':style,'min_zoom':case['detail'][0],'max_zoom':22}]}
 (folder/'config.json').write_text(json.dumps(conf))
def parent_check(case,meta):
 z,x,y=case['parent'];root=CACHE/'cache'/meta['map'];name=meta['group']
 receipt_path=root/name/str(z)/str(x)/(str(y)+'.rms-pages.json')
 expected={r['packet_id']:{k:r[k] for k in ('sha256','bytes','name','label_priority')} for r in json.loads((OUT/case['name']/'expected.json').read_text())}
 if not receipt_path.exists():
  assert MODE=='baseline','adaptive parent must publish complete physical receipt'
  ordinary=root/name/str(z)/str(x)/str(y);proof_path=ordinary.with_name(ordinary.name+'.rms-proof.json');raw=ordinary.read_bytes();proof=json.loads(proof_path.read_text())
  assert proof['map']==meta['map'] and (proof['z'],proof['x'],proof['y'])==(z,x,y) and proof['bytes']==len(raw) and proof['sha256']==hashlib.sha256(raw).hexdigest()
  observed=original_packets(raw).get(name,{});assert observed==expected
  files=[p for p in root.rglob('*') if p.is_file()];assert len(files)==2
  report={'parent':case['parent'],'layout':'ordinary','page_count':1,'physical_zoom_counts':{},'features':len(observed),'wkb_bytes':sum(r['bytes'] for r in observed.values()),'compressed_bytes':len(raw),'receipt_bytes':proof_path.stat().st_size,'allocated_bytes':sum(p.stat().st_blocks*512 for p in files),'digests':{str(p.relative_to(root)):hashlib.sha256(p.read_bytes()).hexdigest() for p in files}}
  return report,{'pages':[{'bbox':[-180,-85,180,85],'bytes':len(raw)}]}
 receipt=json.loads(receipt_path.read_text());assert receipt['format']=='rms-tegola-complete-pages-v1'
 assert (receipt['z'],receipt['x'],receipt['y'])==(z,x,y) and receipt['map']==meta['map'] and receipt['group']==name
 observed={};compressed=0;physical_zooms=collections.Counter()
 for d in receipt['pages']:
  pid=d['id'];assert bool(pid&0x80000000)==(MODE=='adaptive')
  if MODE=='adaptive':
   depth=(pid>>24)&3;cx=(pid>>20)&15;cy=(pid>>16)&15;part=pid&65535
   assert 0<=depth<=3 and cx<2**depth and cy<2**depth and part<128
   physical=(z+depth,(x<<depth)|cx,(y<<depth)|cy);physical_zooms[str(physical[0])]+=1
   source=name+'_xyz_a_'+format(z,'02d')+('_p_'+format(part,'04x') if part else '')
   path=root/source/str(physical[0])/str(physical[1])/str(physical[2])
   if depth:
    bounds=lonlat_bounds(physical,0);assert d['bbox'][0]>=bounds[0]-1e-8 and d['bbox'][1]>=bounds[1]-1e-8 and d['bbox'][2]<=bounds[2]+1e-8 and d['bbox'][3]<=bounds[3]+1e-8
  else:path=root/(name+'_p_'+format(pid,'08x'))/str(z)/str(x)/str(y)
  raw=path.read_bytes()
  assert len(raw)==d['bytes'] and hashlib.sha256(raw).hexdigest()==d['sha256']
  rows=original_packets(raw).get(name,{})
  assert len(rows)==d['features'] and sum(v['bytes'] for v in rows.values())==d['wkb_bytes']
  assert not observed.keys()&rows.keys(),'duplicate full original across pages'
  observed.update(rows);compressed+=len(raw)
 assert observed==expected,(case['name'],len(observed),len(expected))
 assert not (root/name/str(z)/str(x)/str(y)).exists() and not (root/str(z)/str(x)/str(y)).exists()
 files=[p for p in root.rglob('*') if p.is_file()]
 assert len(files)==len(receipt['pages'])+1,(case['name'],len(files),len(receipt['pages']))
 report={'parent':case['parent'],'layout':'paged','page_count':len(receipt['pages']),'physical_zoom_counts':dict(physical_zooms),'features':len(observed),'wkb_bytes':sum(r['bytes'] for r in observed.values()),'compressed_bytes':compressed,'receipt_bytes':receipt_path.stat().st_size,'allocated_bytes':sum(p.stat().st_blocks*512 for p in files),'digests':{str(p.relative_to(root)):hashlib.sha256(p.read_bytes()).hexdigest() for p in files}}
 return report,receipt
def depth_profile(case,query,group):
 if MODE!='adaptive':return None
 z,x,y=case['parent'];prefix=query[:query.index('packing AS MATERIALIZED')].rstrip().rstrip(',')
 final=prefix+" SELECT json_build_object('go',(SELECT use_go FROM choice),'rows',(SELECT count(*) FROM weighted),'weight',(SELECT COALESCE(sum(__rms_cost),0) FROM weighted));"
 raw=ro(f"PREPARE adaptive_depth(int,int,int,text) AS {final} EXECUTE adaptive_depth({z},{x},{y},{quoted(group)});",40)
 result=json.loads(raw);assert result['rows']==case['rows'] and result['go']==(z>=12 and result['weight']<=33554432),result
 print('ADAPTIVE_HYBRID_BRANCH',case['name'],json.dumps(result),flush=True);return result
def sql_profile(case,query,group):
 z,x,y=case['parent']
 # Executed after the timed cold activation; no plan instrumentation enters the
 # measured generation latency. Public fixture, authorized read-only role.
 raw=ro(f"PREPARE adaptive_plan(int,int,int,text) AS {query}; EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) EXECUTE adaptive_plan({z},{x},{y},{quoted(group)});",65)
 plan=json.loads(raw);(OUT/case['name']/'actual-query-plan.json').write_text(json.dumps(plan,indent=2))
 root=plan[0];hot=[]
 def visit(node):
  hot.append({'type':node['Node Type'],'rows':node.get('Actual Rows'),'loops':node.get('Actual Loops'),'ms_inclusive':round(node.get('Actual Total Time',0)*node.get('Actual Loops',1),3),'rows_removed_join':node.get('Rows Removed by Join Filter',0),'temp_read':node.get('Temp Read Blocks',0),'temp_written':node.get('Temp Written Blocks',0),'sort_space':node.get('Sort Space Used',0),'sort_type':node.get('Sort Space Type')})
  for child in node.get('Plans',[]):visit(child)
 visit(root['Plan'])
 result={'execution_ms':root['Execution Time'],'planning_ms':root['Planning Time'],'nodes':sorted(hot,key=lambda n:-n['ms_inclusive'])[:15]}
 print('ADAPTIVE_SQL_PROFILE',MODE,case['name'],json.dumps(result),flush=True)
 return result
def create(case):
 style=profile(case);oracle(case,style);slug=project(case);prefix='/api/projects/'+slug
 table='lines' if case['table'].endswith('_line') else 'areas'
 draft={'title':'Actual private complete parent '+case['name'],'sources':[{'kind':'catalog','id':'source','source_id':'regional','table_id':table}],'nodes':[{'kind':'layer','id':'source','title':'All original source','source_id':'source','style':style,'min_zoom':case['detail'][0],'max_zoom':22}]}
 js(BASE,prefix,'POST',{'title':draft['title'],'clone_configured':False})
 saved=js(BASE,prefix,'PUT',draft);rev=saved['revision']
 plan=js(BASE,prefix+'/tegola/prepare','POST',{'revision':rev,'cache_maxzoom':14})
 assert plan['compile_ready'] and not plan['maplibre_style_compatible'],plan
 export=CACHE/'export'/slug/plan['map'];g=json.loads((export/'export.json').read_text())['source_manifest']['layers'][0]
 assert g['native_original_page_profile']=='rms-pages-v1'
 query=g['native_original_page_sql'];assert query.startswith('/*rms_go_spatial_xyz_hybrid_v1*/')==(MODE=='adaptive')
 meta={'map':plan['map'],'revision':rev,'group':g['name']}
 before=counts();t=time.monotonic();act=js(BASE,prefix+'/tegola/activate','POST',{'revision':rev,'cache_maxzoom':14,'probe':case['detail'],'allow_quantized_preview':True});elapsed=(time.monotonic()-t)*1000;after=counts()
 assert act['active'] and after['direct']==before['direct'] and (after['mvt']==before['mvt']+1 if MODE=='adaptive' else after['mvt']>=before['mvt']+1),(before,after)
 report,receipt=parent_check(case,meta)
 if MODE=='adaptive':
  root_only=max(map(int,report['physical_zoom_counts']))==case['parent'][0]
  if case['name'].startswith('sparse'):assert root_only and report['page_count']==1,report
  print('ADAPTIVE_AUTO_DECISION',case['name'],'weighted_root' if root_only else 'xyz_tree',flush=True)
 report.update(cold_ms=round(elapsed,2),sql_mvt=after['mvt']-before['mvt'],depth=depth_profile(case,query,g['name']),sql_profile=sql_profile(case,query,g['name']))
 (OUT/case['name']/'meta.json').write_text(json.dumps(meta))
 (OUT/case['name']/'initial-parent.json').write_text(json.dumps(report,indent=2))
 print('ADAPTIVE_PARENT',MODE,case['name'],json.dumps({k:v for k,v in report.items() if k!='digests'}),flush=True)
 return meta,receipt
def start_ref(case):
 folder=OUT/case['name'];container=subprocess.check_output(['docker','compose','ps','-q','renderer'],text=True).strip()
 image=subprocess.check_output(['docker','inspect','--format','{{.Config.Image}}',container],text=True).strip();assert image
 name='adaptive-oracle-'+os.environ['GITHUB_RUN_ID']+'-'+str(os.getpid())
 subprocess.check_call(['docker','run','--rm','-d','--name',name,'-p','127.0.0.1:18087:8080','-v',f'{folder}:/oracle:ro','-e','MAP_CONFIG=/oracle/config.json','-e','MAP_RENDERER=cpu','-e','MAP_BIND=0.0.0.0:8080','-e','MAP_DISK_TILE_CACHE_MODE=off',image],stdout=subprocess.DEVNULL)
 for i in range(120):
  try:
   if get('http://127.0.0.1:18087','/healthz')[0]==200:return name
  except OSError:pass
  time.sleep(.5)
 subprocess.call(['docker','rm','-f',name],stdout=subprocess.DEVNULL);raise AssertionError('oracle not ready')
def resources():
 script="""awk '$1=="usage_usec" {print "cpu_us=" $2}' /sys/fs/cgroup/cpu.stat 2>/dev/null || true
 for n in current peak; do if [ -r /sys/fs/cgroup/memory.$n ]; then printf "cgroup_%s=" "$n"; cat /sys/fs/cgroup/memory.$n; fi; done
 awk '/^VmRSS:/ {s+=$2} END {print "rss_bytes=" s*1024}' /proc/[0-9]*/status 2>/dev/null || true"""
 p=subprocess.run(['docker','compose','exec','-T','renderer','sh','-c',script],capture_output=True,text=True,timeout=10)
 if p.returncode!=0:return {}
 out={}
 for line in p.stdout.splitlines():
  if '=' in line:
   k,v=line.split('=',1)
   try:out[k]=int(float(v))
   except ValueError:pass
 return out
def public_signature(raw):
 if raw.startswith(b'\x1f\x8b'):raw=gzip.decompress(raw)
 assert len(raw)<=8*1024*1024
 layers=[]
 for f,w,l in fields(raw):
  assert (f,w)==(3,2);parts=list(fields(l));name=[v.decode() for n,_,v in parts if n==1][0]
  keys=[v.decode() for n,_,v in parts if n==3];vals=[v for n,_,v in parts if n==4];rows=[]
  for n,_,feature in parts:
   if n!=2:continue
   tags=[];geom=[];kind=[]
   for n,w,v in fields(feature):
    if n==2:tags.extend(packed(v) if w==2 else [v])
    if n==3:kind.append(v)
    if n==4:geom.extend(packed(v) if w==2 else [v])
   assert len(kind)==1 and len(tags)%2==0
   props=sorted((keys[tags[i]],base64.b64encode(vals[tags[i+1]]).decode()) for i in range(0,len(tags),2))
   rows.append((kind[0],geom,props))
  layers.append((name,sorted(rows)))
 return hashlib.sha256(json.dumps(sorted(layers),separators=(',',':'),ensure_ascii=False).encode()).hexdigest()
def base_pbf(base):
 saved=js(BASE,'/api/projects/example-tegola-base')
 signatures={}
 for z in (14,15,16,18,22):
  shift=z-14;x=(10274<<shift)+(1<<(shift-1) if shift else 0);y=(6004<<shift)+(1<<(shift-1) if shift else 0)
  path=f'/api/projects/example-tegola-base/tegola/tiles/{z}/{x}/{y}.pbf?'+urllib.parse.urlencode({'map':base['map'],'rev':saved['revision']})
  before=counts();code,raw=get(BASE,path);assert code==200
  sig=public_signature(raw);after=counts()
  if PHASE=='restart':assert after==before,(z,before,after)
  code,repeat=get(BASE,path);assert code==200 and public_signature(repeat)==sig and counts()==after
  signatures[str(z)]=sig
  print('ADAPTIVE_STANDARD_MATERIALIZED',z,len(raw),'source_calls',after['mvt']-before['mvt'],'exact_repeat',True,flush=True)
 f=OUT/'base-pbf.json'
 if PHASE=='initial':f.write_text(json.dumps(signatures))
 else:assert json.loads(f.read_text())==signatures
def cohort(case,meta,receipt,tiles,label):
 prefix='/api/projects/'+project(case);before=counts();resources0=resources();barrier=threading.Barrier(len(tiles))
 def f(tile):
  z,x,y=tile;path=f'/composite/{z}/{x}/{y}.png?layers=source&renderer=cpu'
  barrier.wait(timeout=15);t=time.monotonic();code,raw=get(BASE,prefix+path);native_ms=(time.monotonic()-t)*1000
  assert code==200,(tile,code,raw[:200])
  t=time.monotonic();ref,rr=get('http://127.0.0.1:18087',path);oracle_ms=(time.monotonic()-t)*1000;assert ref==200
  a,b=Image.open(io.BytesIO(raw)).convert('RGBA'),Image.open(io.BytesIO(rr)).convert('RGBA')
  assert a.tobytes()==b.tobytes(),(MODE,case['name'],tile,'native exact RGBA mismatch')
  # The rich active label halo is 1200 px, larger than paint padding.
  bbox=lonlat_bounds(tile,1200)
  selected=[d for d in receipt['pages'] if d['bbox'][0]<=bbox[2] and d['bbox'][2]>=bbox[0] and d['bbox'][1]<=bbox[3] and d['bbox'][3]>=bbox[1]]
  return {'tile':tile,'native_ms':round(native_ms,3),'oracle_ms':round(oracle_ms,3),'rgba':hashlib.sha256(a.tobytes()).hexdigest(),'nonempty':bool(a.getchannel('A').getbbox()),'bbox_selected_pages':len(selected),'bbox_selected_compressed_bytes':sum(d['bytes'] for d in selected)}
 with concurrent.futures.ThreadPoolExecutor(max_workers=len(tiles)) as pool:rows=list(pool.map(f,tiles))
 after=counts();resources1=resources();assert after==before,(MODE,case['name'],label,'unexpected child SQL',before,after)
 lat=[r['native_ms'] for r in rows];summary={'mode':MODE,'case':case['name'],'phase':PHASE,'label':label,'clients':len(tiles),'p50_ms':percentile(lat,.5),'p95_ms':percentile(lat,.95),'max_ms':max(lat),'rows':rows,'sql_mvt':0,'sql_direct':0,'renderer_cpu_us':resources1.get('cpu_us',0)-resources0.get('cpu_us',0) if 'cpu_us' in resources0 and 'cpu_us' in resources1 else None,'renderer_rss_sample_bytes':resources1.get('rss_bytes'),'renderer_cgroup_peak_bytes':resources1.get('cgroup_peak')}
 print('ADAPTIVE_COHORT',json.dumps(summary),flush=True);return summary
def run_case(case):
 folder=OUT/case['name']
 if PHASE=='initial':meta,receipt=create(case)
 else:
  meta=json.loads((folder/'meta.json').read_text());report,receipt=parent_check(case,meta)
  old=json.loads((folder/'initial-parent.json').read_text());assert report['digests']==old['digests']
 status=js(BASE,'/api/projects/'+project(case)+'/tegola/status');assert status['selected'] and status['available'] and status['map']==meta['map'] and status['maplibre_unsupported'] is True
 z,x,y=case['parent'];before=counts();code,_=get(BASE,'/api/projects/'+project(case)+f'/tegola/tiles/{z}/{x}/{y}.pbf?'+urllib.parse.urlencode({'map':meta['map'],'rev':meta['revision']}))
 assert code==400 and counts()==before
 oracle_name=start_ref(case)
 try:
  z,x,y=case['detail']
  if case['name'].startswith('sparse'):
   tile=(z,x+(1 if PHASE=='restart' else 0),y+1)
   cohorts=[cohort(case,meta,receipt,[tile],'sparse-single')]
  else:
   # Distinct previously unrendered children under exactly one parent;
   # no final disk PNG cache, no repeated same-key in each cohort.
   # Activation was targets[0]; both phases cover distinct occupied children.
   offset=1 if PHASE=='initial' else 10
   one=tuple(case['targets'][offset]);tiles=[tuple(t) for t in case['targets'][offset+1:offset+9]]
   assert all((tx>>8,ty>>8)==tuple(case['parent'][1:]) for _,tx,ty in [one]+tiles)
   cohorts=[cohort(case,meta,receipt,[one],'dense-single'),cohort(case,meta,receipt,tiles,'dense-eight')]
  assert any(r['nonempty'] for c in cohorts for r in c['rows']) or case['name'].startswith('sparse'),'dense fixture viewport did not render source geometry'
  final,_=parent_check(case,meta);old=json.loads((folder/'initial-parent.json').read_text());assert final['digests']==old['digests']
  (folder/(PHASE+'-cohorts.json')).write_text(json.dumps(cohorts,indent=2))
 finally:subprocess.call(['docker','rm','-f',oracle_name],stdout=subprocess.DEVNULL)
if PHASE=='choose':choose_cases()
else:
 cases=json.loads(CASES.read_text());before=counts()
 base=js(BASE,'/api/projects/example-tegola-base/tegola/status')
 assert base['available'] and base['maplibre_unsupported'] is False
 base_export=CACHE/'export'/'example-tegola-base'/base['map']/'export.json';assert json.loads(base_export.read_text())['source_manifest'].get('cache_layout') is None
 base_pbf(base)
 for case in cases:run_case(case)
 print('ADAPTIVE_REAL_PASS',MODE,PHASE,'same real source exact complete WKB/typed props, native independent PNG, ordinary PBF aggregate unchanged',flush=True)
