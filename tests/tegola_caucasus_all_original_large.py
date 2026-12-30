"""Actual public North Caucasus full-original native parent/regression.
Only read-only source SQL; a disposable saved project and a standalone
GeoJSON oracle rendered by the exact same CPU engine. No synthetic source rows.
"""
import base64,collections,concurrent.futures,gzip,hashlib,io,json,math,os,pathlib,re,struct,subprocess,sys,threading,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
BASE=sys.argv[1].rstrip('/');OUT=pathlib.Path(sys.argv[2]).resolve();PHASE=sys.argv[3]
OUT.mkdir(parents=True,exist_ok=True)
PARENT=(14,10273,6004);DETAIL=(22,2630091,1537203);WORLD=20037508.342789244
PROJECT='caucasus-all-original-actual';PREFIX='/api/projects/'+PROJECT
GEN=pathlib.Path('store/generations/active').read_text().strip();assert re.fullmatch('[0-9a-f]{16}',GEN)
SCHEMA='map_region_'+GEN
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
 q="""SELECT json_build_object('mvt',coalesce(sum(calls) FILTER(WHERE query ILIKE '%ST_AsMVT(%'),0),'direct',coalesce(sum(calls) FILTER(WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT ILIKE '%ST_AsMVT%'),0)) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='region_reader')"""
 return json.loads(sql(q))
def quoted(v):return "'"+str(v).replace("'","''")+"'"
def frame(tile):
 z,x,y=tile;return f"ST_Expand(ST_TileEnvelope({z},{x},{y}),{2*WORLD/(256*2**z)}*64)"
def distribution(table,tile,extra=''):
 z,x,y=tile;b=frame(tile)
 q=f"""WITH raw AS MATERIALIZED(SELECT ST_GeometryType(way) AS typ,kind,octet_length(ST_AsBinary(ST_Transform(way,4326),'NDR')) AS n FROM {SCHEMA}.{table} WHERE way && {b} AND ST_Intersects(way,{b}) {extra})
 SELECT json_build_object('rows',count(*),'raw_wkb_bytes',coalesce(sum(n),0),'max_wkb_bytes',coalesce(max(n),0),'p95_wkb_bytes',percentile_disc(.95) WITHIN GROUP(ORDER BY n),'over_64k',count(*) FILTER(WHERE n>65536),'packet_chunks',coalesce(sum((n+1399)/1400),0),'types',(SELECT json_object_agg(typ,c) FROM (SELECT typ,count(*) AS c FROM raw GROUP BY typ) s)) FROM raw"""
 return json.loads(ro(q))
def distributions():
 result=[]
 for tile in (PARENT,):
  for table in ('planet_osm_line','planet_osm_polygon'):
   try:d=distribution(table,tile)
   except (RuntimeError,subprocess.TimeoutExpired):d={'error':'bounded original distribution unavailable'}
   row={'tile':tile,'table':table,**d};result.append(row);print('CAUCASUS_ORIGINAL_DISTRIBUTION',json.dumps(row),flush=True)
 (OUT/'original-source-distribution.json').write_text(json.dumps(result,indent=2))
def choose_type(table,tile):
 z,x,y=tile;b=f'ST_TileEnvelope({z},{x},{y})'
 kind="kind='road'" if table.endswith('_line') else "kind IN ('building','building_part','landuse','green','water','natural','amenity','leisure','other')"
 q=f"""WITH c AS (SELECT id,kind,category,way,ST_PointOnSurface(ST_Intersection(way,{b})) AS pt FROM {SCHEMA}.{table} WHERE {kind} AND way&&{b} AND ST_Intersects(way,{b}) AND NOT ST_IsEmpty(way))
 SELECT json_build_object('id',id,'kind',kind,'category',category,'x',ST_X(pt),'y',ST_Y(pt),'original_wkb_bytes',octet_length(ST_AsBinary(ST_Transform(way,4326),'NDR')),'original_sha256',encode(sha256(ST_AsBinary(ST_Transform(way,4326),'NDR')),'hex'),'z14_quantization_collapses',(ST_AsMVTGeom(way,ST_TileEnvelope(14,10273,6004),4096,1024,true) IS NULL)) FROM c WHERE ST_GeometryType(pt)='ST_Point' AND NOT ST_IsEmpty(pt) ORDER BY CASE WHEN kind='building' THEN 0 WHEN kind='building_part' THEN 1 ELSE 2 END,ST_Area(ST_Envelope(way)),id LIMIT 1"""
 raw=ro(q);assert raw,(table,tile,'no real source feature');return json.loads(raw)
def source_oracle(table,chosen,id,style,min_zoom):
 b=frame(PARENT);where=f"way&&{b} AND ST_Intersects(way,{b})"
 q=f"""WITH rows AS MATERIALIZED(SELECT id,way,name,label_priority,ST_AsBinary(ST_Transform(way,4326),'NDR') AS wkb FROM {SCHEMA}.{table} WHERE {where})
 SELECT json_build_object('geojson',json_build_object('type','FeatureCollection','features',coalesce(json_agg(json_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(way,4326),15)::json,'properties',json_build_object('name',name,'label_priority',label_priority)) ORDER BY ST_XMin(Box3D(way)),ST_YMin(Box3D(way)),id),'[]'::json)),'original',coalesce(json_agg(json_build_object('packet_id',md5(id::text),'sha256',encode(sha256(wkb),'hex'),'bytes',octet_length(wkb),'name',name,'label_priority',label_priority,'crosses_parent',NOT ST_Covers(ST_TileEnvelope(14,10273,6004),way)) ORDER BY id),'[]'::json)) FROM rows"""
 data=json.loads(ro(q));assert data['original'];(OUT/f'oracle-{id}.geojson').write_text(json.dumps(data['geojson'],separators=(',',':')))
 (OUT/f'original-{id}-expected.json').write_text(json.dumps(data['original'],indent=2))
 report={'leaf':id,'kind':'ALL','category':'ALL','rows':len(data['original']),'wkb_bytes':sum(r['bytes'] for r in data['original']),'max_bytes':max(r['bytes'] for r in data['original']),'over64k':sum(r['bytes']>65536 for r in data['original']),'chunks':sum((r['bytes']+1399)//1400 for r in data['original']),'cross_parent_full_features':sum(r['crosses_parent'] for r in data['original']),'min_zoom':min_zoom}
 print('CAUCASUS_ORIGINAL_SELECTED',json.dumps(report),flush=True)
 return {'id':id,'title':id,'kind':'geojson','path':f'/oracle/oracle-{id}.geojson','style':style,'min_zoom':min_zoom,'max_zoom':22},report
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
def point_oracle(style):
 b=frame(PARENT)
 data=json.loads(ro(f"""SELECT json_build_object('geojson',json_build_object('type','FeatureCollection','features',coalesce(json_agg(json_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(way,4326),15)::json,'properties',json_build_object('name',name,'label_priority',label_priority)) ORDER BY ST_X(way),ST_Y(way),id),'[]'::json)),'original',coalesce(json_agg(json_build_object('coord','rmspt1:'||encode(substring(ST_AsBinary(ST_Transform(way,4326),'XDR') from 6 for 16),'hex'),'name',name,'label_priority',label_priority) ORDER BY ST_X(way),ST_Y(way),id),'[]'::json)) FROM {SCHEMA}.planet_osm_point WHERE way&&{b} AND ST_Intersects(way,{b})"""))
 assert data['original'],'no actual points in selected full parent'
 (OUT/'oracle-points.geojson').write_text(json.dumps(data['geojson'],separators=(',',':')))
 (OUT/'original-points-expected.json').write_text(json.dumps(data['original'],indent=2))
 print('CAUCASUS_ORIGINAL_ALL_POINTS',len(data['original']),flush=True)
 return {'id':'points','title':'Points','kind':'geojson','path':'/oracle/oracle-points.geojson','style':style,'min_zoom':22,'max_zoom':22}
def point_packets(raw,name):
 result=[]
 for f,w,layer in fields(gzip.decompress(raw)):
  assert (f,w)==(3,2);parts=list(fields(layer));lname=[v.decode() for n,_,v in parts if n==1][0]
  assert lname==name
  keys=[v.decode() for n,_,v in parts if n==3];vals=[scalar(v) for n,_,v in parts if n==4]
  for n,_,feature in parts:
   if n!=2:continue
   tags=[]
   for n,w,v in fields(feature):
    if n==2:tags.extend(packed(v) if w==2 else [v])
   assert len(tags)%2==0;props={}
   for i in range(0,len(tags),2):
    k=keys[tags[i]];assert k not in props;props[k]=vals[tags[i+1]]
   coord=props['__rms_point_coordinates'];assert re.fullmatch('rmspt1:[0-9a-f]{32}',coord)
   result.append({'coord':coord,'name':props.get('name'),'label_priority':props.get('label_priority')})
 return result
def verify_parent(meta):
 root=pathlib.Path('store/cache/tegola/cache')/meta['map'];z,x,y=PARENT
 assert not (root/str(z)/str(x)/str(y)).exists()
 disk=[]
 for leaf,name in sorted(meta['groups'].items()):
  path=root/name/str(z)/str(x)/str(y);proof=path.with_name(path.name+'.rms-proof.json');assert path.is_file() and proof.is_file()
  raw=path.read_bytes();p=json.loads(proof.read_text());assert len(raw)==p['bytes'] and hashlib.sha256(raw).hexdigest()==p['sha256']
  if leaf=='points':
   observed=point_packets(raw,name);expected=json.loads((OUT/'original-points-expected.json').read_text())
   count=lambda rows:collections.Counter(json.dumps(v,sort_keys=True) for v in rows)
   assert count(observed)==count(expected),(leaf,len(observed),len(expected),'full exact points and typed properties mismatch')
   disk.append({'leaf':leaf,'group':name,'rows':len(observed),'shard_bytes':len(raw),'proof_bytes':proof.stat().st_size,'sha256':p['sha256']})
   continue
  observed=original_packets(raw).get(name,{})
  expected={r['packet_id']:{k:r[k] for k in ('sha256','bytes','name','label_priority')} for r in json.loads((OUT/f'original-{leaf}-expected.json').read_text())}
  assert observed==expected,(leaf,len(observed),len(expected),'full original WKB/typed props mismatch')
  disk.append({'leaf':leaf,'group':name,'rows':len(observed),'wkb_bytes':sum(v['bytes'] for v in observed.values()),'shard_bytes':len(raw),'proof_bytes':proof.stat().st_size,'sha256':p['sha256']})
 files=[f for f in root.rglob('*') if f.is_file()]
 total={'groups':disk,'file_count':len(files),'total_disk_bytes':sum(f.stat().st_size for f in files),'allocated_disk_bytes':sum(f.stat().st_blocks*512 for f in files)}
 print('CAUCASUS_ORIGINAL_PARENT_PROOF',json.dumps(total),flush=True)
 return total
def start_oracle():
 image=subprocess.check_output(['docker','inspect','--format','{{.Config.Image}}',subprocess.check_output(['docker','compose','ps','-q','renderer'],text=True).strip()],text=True).strip();assert image
 name='caucasus-original-oracle-'+os.environ['GITHUB_RUN_ID']+'-'+str(os.getpid())
 subprocess.check_call(['docker','run','--rm','-d','--name',name,'-p','127.0.0.1:18087:8080','-v',f'{OUT}:/oracle:ro','-e','MAP_CONFIG=/oracle/original-oracle-config.json','-e','MAP_RENDERER=cpu','-e','MAP_BIND=0.0.0.0:8080','-e','MAP_DISK_TILE_CACHE_MODE=off',image],stdout=subprocess.DEVNULL)
 for i in range(120):
  try:
   if get('http://127.0.0.1:18087','/healthz')[0]==200:return name
  except OSError:pass
  time.sleep(.5)
 subprocess.call(['docker','rm','-f',name],stdout=subprocess.DEVNULL);raise AssertionError('standalone native oracle not ready')
def compare(tile,measure=None):
 z,x,y=tile
 query=urllib.parse.urlencode({'layers':'road,latent,points','renderer':'cpu','priorities':'0,1,2'})
 path=f'/composite/{z}/{x}/{y}.png?'+query
 start=time.monotonic();status,raw=get(BASE,PREFIX+path);native_ms=round((time.monotonic()-start)*1000,2);assert status==200,(tile,status,raw[:200])
 start=time.monotonic();ref_status,ref=get('http://127.0.0.1:18087',path);oracle_ms=round((time.monotonic()-start)*1000,2);assert ref_status==200,(tile,ref_status)
 if measure is not None:measure.update(native_ms=native_ms,oracle_ms=oracle_ms)
 a=Image.open(io.BytesIO(raw)).convert('RGBA');b=Image.open(io.BytesIO(ref)).convert('RGBA')
 assert a.size==b.size==(256,256) and a.tobytes()==b.tobytes(),(tile,'native exact RGBA mismatch')
 (OUT/f'original-{PHASE}-{z}-{x}-{y}.png').write_bytes(raw)
 return hashlib.sha256(a.tobytes()).hexdigest()
def render_cohort(tiles):
 before=counts();barrier=threading.Barrier(len(tiles))
 def f(tile):
  barrier.wait(timeout=15);t=time.monotonic();measures={};sha=compare(tile,measures);return {'tile':tile,'sha':sha,'end_to_end_compare_ms':round((time.monotonic()-t)*1000,2),**measures}
 with concurrent.futures.ThreadPoolExecutor(max_workers=len(tiles)) as pool:rows=list(pool.map(f,tiles))
 after=counts();assert after==before,(before,after,'unexpected child SQL')
 print('CAUCASUS_ORIGINAL_NATIVE_COHORT',json.dumps({'phase':PHASE,'rows':rows,'before':before,'after':after}),flush=True)
 return rows
# Ensure standard bedrock base remains active and public.
listing=js(BASE,'/api/projects');assert listing['default_project']=='example-tegola-base'
basic=js(BASE,'/api/projects/example-tegola-base/tegola/status');assert basic['available'] and basic['maplibre_unsupported'] is False
if PHASE=='reported':
    project='/api/projects/example-usgs-civil'
    listing=js(BASE,'/api/projects')
    if not any(item['id']=='example-usgs-civil' for item in listing['projects']):
        js(BASE,project,'POST',{'title':'USGS Civil','preset':'usgs-civil'})
    saved=js(BASE,project);revision=saved['revision']
    plan=js(BASE,project+'/tegola/plan','POST',{'revision':revision,'cache_maxzoom':22})
    assert plan['compile_ready'] and not plan['issues'] and plan['native_confirmation_ready'],plan
    active=js(BASE,project+'/tegola/activate','POST',{'revision':revision,'cache_maxzoom':22,'probe':list(PARENT),'allow_quantized_preview':True})
    assert active['active'] and active['data_revision']==GEN and active['physical_maxzoom']==22,active
    layers=js(BASE,project+'/layers')
    evidence=[]
    for z,x,y in [(10,647,377),(10,647,376),(9,320,188)]:
        ids=[layer['id'] for layer in layers if layer.get('visible') and layer.get('opacity',1)>0 and layer.get('min_zoom',0)<=z<=layer.get('max_zoom',22)]
        assert ids and len(ids)<=32,ids
        path=project+f'/composite/{z}/{x}/{y}.png?'+urllib.parse.urlencode({'layers':','.join(ids),'renderer':'cpu'})
        before=counts();started=time.monotonic();code,body=get(BASE,path);cold=time.monotonic()-started
        assert code==200 and body.startswith(bytes.fromhex('89504e470d0a1a0a')),(z,x,y,code,body[:512])
        first=Image.open(io.BytesIO(body)).convert('RGBA')
        assert first.size==(256,256) and first.getchannel('A').getbbox() and len(first.getcolors(65537))>1
        after=counts();started=time.monotonic();again,warm_body=get(BASE,path);warm=time.monotonic()-started
        assert again==200 and after==counts(),(z,x,y,again,after,counts())
        assert Image.open(io.BytesIO(warm_body)).convert('RGBA').tobytes()==first.tobytes()
        first.save(OUT/f'reported-{z}-{x}-{y}.png')
        evidence.append({'tile':[z,x,y],'layers':ids,'cold_s':cold,'warm_s':warm,'cold_sql':{k:after[k]-before[k] for k in after},'warm_sql':0,'rgba_sha256':hashlib.sha256(first.tobytes()).hexdigest()})
    assert js(BASE,project)['revision']==revision and js(BASE,project)['active']==saved['active']
    (OUT/'reported-stock-tiles.json').write_text(json.dumps(evidence,indent=2))
    print('CAUCASUS_REPORTED_STOCK_TILES_PASS',json.dumps(evidence),flush=True)
    raise SystemExit(0)

if PHASE=='initial':
 distributions()
 line={};area={}
 print('CAUCASUS_ORIGINAL_ALL_SOURCE_NO_FILTER',flush=True)
 label={'field':'name','size':14,'color':[0.05,0.05,0.05,1],'halo':[1,1,1,1],'halo_width':1.5,'min_zoom':18,'max_zoom':22,'priority_field':'label_priority','font_family':'liberation_sans'}
 blank={'fill':[0,0,0,0],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0,'generalize':False}
 line_style={**blank,'stroke':[0.1,0.3,0.8,1],'width':4,'generalize':True,'generalization':{'max_zoom':22,'line_tolerance_px':0.5,'min_polygon_bbox_px2':0,'min_line_extent_px':1.0,'point_cell_px':0,'polygon_tolerance_px':0,'aggregate_buildings':False},'label':{**label,'placement':'line','line_layout':'follow_curve','max_turn_deg':45,'repeat_distance':180}}
 area_style={**blank,'fill':[0.65,0.84,0.6,1],'stroke':[0.15,0.35,0.12,1],'width':1,'label':{**label,'min_zoom':22,'placement':'polygon'}}
 road_cfg,road_report=source_oracle('planet_osm_line',line,'road',line_style,18);area_cfg,area_report=source_oracle('planet_osm_polygon',area,'latent',area_style,22)
 assert road_report['rows']==107 and area_report['rows']==28 and area_report['over64k']==2,(road_report,area_report)
 point_style={**blank,'point':[0.7,0.12,0.2,1],'radius':3,'label':{**label,'min_zoom':22,'placement':'point'}}
 point_cfg=point_oracle(point_style)
 (OUT/'original-oracle-config.json').write_text(json.dumps({'renderer':'cpu','layers':[road_cfg,area_cfg,point_cfg]}))
 config_path=pathlib.Path('store/generations')/GEN/'style/config.json'
 if not config_path.exists():config_path=pathlib.Path('store/generations')/GEN/'config.json'
 cat=json.loads(config_path.read_text())['catalog']['sources']
 points_tables=[t['id'] for source in cat if source['id']=='regional' for t in source['tables'] if t['table']=='planet_osm_point']
 assert len(points_tables)==1,points_tables
 points_table=points_tables[0]
 eq=lambda col,v:{'op':'eq','column':col,'value':v}
 pred=lambda f:{'op':'and','children':[eq('kind',f['kind']),eq('category',f['category'])]}
 draft={'title':'Actual public original geometry','sources':[{'kind':'catalog','id':'areas','source_id':'regional','table_id':'areas'},{'kind':'catalog','id':'lines','source_id':'regional','table_id':'lines'},{'kind':'catalog','id':'points','source_id':'regional','table_id':points_table}],'nodes':[
 {'kind':'layer','id':'road','title':'Road','source_id':'lines','style':line_style,'min_zoom':18,'max_zoom':22},
 {'kind':'layer','id':'latent','title':'Latent area detail','source_id':'areas','style':area_style,'min_zoom':22,'max_zoom':22},{'kind':'layer','id':'points','title':'All exact points','source_id':'points','style':point_style,'min_zoom':22,'max_zoom':22}]}
 js(BASE,PREFIX,'POST',{'title':draft['title'],'clone_configured':False})
 saved=js(BASE,PREFIX,'PUT',draft);rev=saved['revision']
 plan=js(BASE,PREFIX+'/tegola/prepare','POST',{'revision':rev,'cache_maxzoom':14})
 assert plan['compile_ready'] and not plan['maplibre_style_compatible'],plan
 root=pathlib.Path('store/cache/tegola/export')/PROJECT/plan['map'];manifest=json.loads((root/'export.json').read_text())
 groups=manifest['source_manifest']['layers']
 assert len(groups)==3,groups
 originals=[g for g in groups if g.get('native_original_wkb_encoding')=='rmsw1']
 assert len(originals)==2 and all(g['geometry_type']=='Point' and g.get('native_original_wkb_max_bytes')==2097152 and '__rms_full_geometry' in g['fields'] for g in originals),groups
 assert {g['original_geometry_type'] for g in originals}=={'MultiLineString','MultiPolygon'}
 assert sum(g.get('native_point_coordinates')=='rmspt1' for g in groups)==1,groups
 bindings=json.loads((root/'bindings'/(rev+'.json')).read_text())['leaves']
 meta={'map':plan['map'],'revision':rev,'groups':{leaf:bindings[leaf]['source_layer'] for leaf in ('road','latent','points')},'detail':DETAIL}
 (OUT/'original-project-meta.json').write_text(json.dumps(meta))
 before=counts()
 code,raw=get(BASE,PREFIX+'/tegola/activate','POST',{'revision':rev,'cache_maxzoom':14,'probe':list(DETAIL),'allow_quantized_preview':True})
 if code!=200:
  print('CAUCASUS_ORIGINAL_ACTIVATION_TYPED_FAILURE',code,raw.decode(errors='replace')[:1000],flush=True);raise AssertionError('actual original activation failed')
 act=json.loads(raw);after=counts();assert act['active'] and after['mvt']==before['mvt']+1 and after['direct']==before['direct'],(before,after)
 print('CAUCASUS_ORIGINAL_PARENT_COLD',json.dumps({'before':before,'after':after,'parent':PARENT,'probe':DETAIL}),flush=True)
 disk=verify_parent(meta);(OUT/'original-parent-initial.json').write_text(json.dumps(disk,indent=2))
else:
 meta=json.loads((OUT/'original-project-meta.json').read_text());disk=verify_parent(meta);assert disk==json.loads((OUT/'original-parent-initial.json').read_text()),'original parent changed on restart'
status=js(BASE,PREFIX+'/tegola/status');assert status['selected'] and status['available'] and status['data_revision']==GEN and status['map']==meta['map'] and status['maplibre_unsupported'] is True
before=counts();code,_=get(BASE,PREFIX+f'/tegola/tiles/14/{PARENT[1]}/{PARENT[2]}.pbf?'+urllib.parse.urlencode({'map':meta['map'],'rev':meta['revision']}));assert code==400 and counts()==before
oracle=start_oracle()
try:
 # Latent leaf is absent at physical z14 paint but its actual z22 image
 # must be nonempty and byte-exact from already-published parent data.
 before=counts();tz,tx,ty=DETAIL
 latent_path=f'/composite/{tz}/{tx}/{ty}.png?'+urllib.parse.urlencode({'layers':'latent','renderer':'cpu'})
 lc,lr=get(BASE,PREFIX+latent_path);oc,orr=get('http://127.0.0.1:18087',latent_path)
 assert lc==oc==200
 li,oi=Image.open(io.BytesIO(lr)).convert('RGBA'),Image.open(io.BytesIO(orr)).convert('RGBA')
 assert li.getchannel('A').getbbox() and li.tobytes()==oi.tobytes() and counts()==before
 li.save(OUT/f'original-latent-{PHASE}.png')
 print('CAUCASUS_ORIGINAL_LATENT_Z22_PASS exact nonempty native image SQL0',PHASE,flush=True)
 z,x,y=DETAIL
 # The startup parent interior covers these exact z22 children and their
 # shared overlay query. Unseen restart siblings cannot hit final PNG.
 offset=0 if PHASE=='initial' else 4
 tiles=[(z,x+offset+i%4,y+i//4) for i in range(8)]
 assert all((tx>>8,ty>>8)==PARENT[1:] for tz,tx,ty in tiles)
 single=(z,x+8+(1 if PHASE=='restart' else 0),y)
 assert (single[1]>>8,single[2]>>8)==PARENT[1:]
 render_cohort([single])
 render_cohort(tiles)
 # This actual z18 child lies within the z14 parent plus 64px source
 # buffer for the 1200px native overlay halo. z15 is intentionally not
 # claimed: its rich halo would require a coarser original parent.
 middle=(18,(x>>4)+(1 if PHASE=='restart' else 0),y>>4)
 before_middle=counts();compare(middle);assert counts()==before_middle
 print('CAUCASUS_ORIGINAL_Z18_COVERED_PASS',PHASE,middle,flush=True)
 if PHASE=='restart':
  # Prior first child remains identical, as well as all unseen siblings.
  before=counts();actual=compare(DETAIL);old=Image.open(OUT/f'original-initial-{z}-{x}-{y}.png').convert('RGBA')
  assert actual==hashlib.sha256(old.tobytes()).hexdigest() and counts()==before
 assert verify_parent(meta)==disk,'unseen children created additional parent source files'
 print('CAUCASUS_ORIGINAL_REAL_PASS all source lines/polygons including two >64KiB plus exact points, latent z22 full original WKB, independent RGBA, one z14 MVT, eight unseen sibling clients SQL0, private PBF denied',PHASE,flush=True)
finally:subprocess.call(['docker','rm','-f',oracle],stdout=subprocess.DEVNULL)
