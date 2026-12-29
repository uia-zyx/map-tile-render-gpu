"""Synthetic MVT fixture, real native renderer. The fixture's raw data is not
an external source and contains no protected/reference map content."""
import gzip, hashlib, io, json, os, pathlib, shlex, sqlite3, subprocess, sys, tempfile
from PIL import Image
from metatile_http_smoke import Native,bbox,xyz,wms,meta

ROOT=pathlib.Path(__file__).resolve().parents[1]
Z,X,Y=2,1,1

def varint(n):
 out=bytearray()
 while n>127:out.append((n&127)|128);n>>=7
 out.append(n);return bytes(out)
def vi(f,v):return varint(f<<3)+varint(v)
def msg(f,data):return varint((f<<3)|2)+varint(len(data))+data
def packed(f,nums):return msg(f,b''.join(map(varint,nums)))
def zig(n):return (n<<1)^(n>>63)
def geom(parts,kind):
 out=[];x=y=0
 for part in parts:
  if kind==1:
   out.append((len(part)<<3)|1);points=part
  else:
   out.append(9);points=part[:1]
  for a,b in points:out.extend([zig(a-x),zig(b-y)]);x,y=a,b
  if kind!=1:
   out.append(((len(part)-1)<<3)|2)
   for a,b in part[1:]:out.extend([zig(a-x),zig(b-y)]);x,y=a,b
  if kind==3:out.append(15)
 return out

def feature(kind,parts,tag):return vi(1,1+parts[0][0][0]*4096+parts[0][0][1])+packed(2,tag)+vi(3,kind)+packed(4,geom(parts,kind))
def layer(name,features):
 keys=['kind','rank','secret'];values=[msg(1,b'keep'),vi(5,3),msg(1,b'never expose secret'),msg(1,b'drop'),vi(5,1)]
 return msg(1,name.encode())+b''.join(msg(2,f) for f in features)+b''.join(msg(3,k.encode()) for k in keys)+b''.join(msg(4,v) for v in values)+vi(5,4096)+vi(15,2)

def fixture_blob():
 keep=[0,0,1,1,2,2];drop=[0,3,1,1];low=[0,0,1,4]
 point=feature(1,[[(2800,800)]],keep)
 line=feature(2,[[(400,2400),(2000,2400)]],keep)
 polygon=feature(3,[[(256,256),(1536,256),(1536,1536),(256,1536)],[(512,512),(512,1024),(1024,1024),(1024,512)]],keep)
 return msg(3,layer('selected',[point,line,polygon,feature(1,[[(3500,3500)]],drop),feature(1,[[(2800,2800)]],low)]))+msg(3,layer('ignored',[feature(1,[[(3500,800)]],keep)]))

def make_archive(path):
 with sqlite3.connect(path) as db:
  db.executescript('CREATE TABLE metadata(name TEXT PRIMARY KEY,value TEXT);CREATE TABLE tiles(zoom_level INTEGER,tile_column INTEGER,tile_row INTEGER,tile_data BLOB,PRIMARY KEY(zoom_level,tile_column,tile_row));')
  db.executemany('INSERT INTO metadata VALUES(?,?)',[('name','vector fixture'),('format','pbf'),('minzoom','2'),('maxzoom','2'),('json',json.dumps({'vector_layers':[{'id':'selected','fields':{'kind':'String','rank':'Number','secret':'String'}},{'id':'ignored','fields':{}}]}))])
  raw=fixture_blob()
  db.executemany('INSERT INTO tiles VALUES(?,?,?,?)',[(Z,X,(1<<Z)-1-Y,gzip.compress(raw)),(Z,2,1,raw),(Z,2,2,b'broken bytes')])

def make_normalized(path,flat):
 # Common normalized schema: content-addressed tiles, deduplicated image
 # data, unique XYZ/TMS coordinates and public standard tiles view.
 import hashlib
 with sqlite3.connect(flat) as src, sqlite3.connect(path) as db:
  db.executescript('CREATE TABLE metadata(name TEXT PRIMARY KEY,value TEXT);CREATE TABLE map(zoom_level INTEGER,tile_column INTEGER,tile_row INTEGER,tile_id TEXT,PRIMARY KEY(zoom_level,tile_column,tile_row));CREATE TABLE images(tile_id TEXT PRIMARY KEY,tile_data BLOB);CREATE VIEW tiles AS SELECT map.zoom_level,map.tile_column,map.tile_row,images.tile_data FROM map JOIN images USING(tile_id);')
  db.executemany('INSERT INTO metadata VALUES(?,?)',src.execute("SELECT name,value FROM metadata WHERE name NOT IN ('minzoom','maxzoom')"))
  db.execute("INSERT INTO metadata VALUES('bounds','-90,-66,90,66')")
  for z,x,row,blob in src.execute('SELECT zoom_level,tile_column,tile_row,tile_data FROM tiles'):
   key=hashlib.sha256(blob).hexdigest()
   db.execute('INSERT OR IGNORE INTO images VALUES(?,?)',(key,blob))
   db.execute('INSERT INTO map VALUES(?,?,?,?)',(z,x,row,key))
  # A second tile references the same blob, no duplicate image or rewritten source.
  db.execute('INSERT INTO map SELECT zoom_level,0,tile_row,tile_id FROM map WHERE tile_column=1 AND tile_row=2')
  assert db.execute('SELECT count(*) FROM images').fetchone()==(3,)
  assert db.execute('SELECT count(*) FROM tiles').fetchone()==(4,)

def helper(path,mode,*args):
 return subprocess.run(['python3','-I',str(ROOT/'src/server/api/vector_mbtiles.py'),mode,str(path),'selected','["kind","rank"]',*map(str,args)],capture_output=True,timeout=10)

def helper_checks(work):
 path=work/'native.mbtiles';make_archive(path)
 r=helper(path,'inspect');assert r.returncode==0,r.stderr;assert json.loads(r.stdout)=={'min_zoom':2,'max_zoom':2,'fields':{'kind':'String','rank':'Number'}}
 r=helper(path,'tile',Z,X,Y);assert r.returncode==0,r.stderr;data=json.loads(r.stdout)
 assert len(data['features'])==5 and {f['geometry']['type'] for f in data['features']}=={'Point','LineString','Polygon'};assert 'secret' not in r.stdout.decode()
 assert len(next(f for f in data['features'] if f['geometry']['type']=='Polygon')['geometry']['coordinates'])==2
 assert json.loads(helper(path,'tile',Z,X,2).stdout)['features']==[],'TMS inversion must use correct row'
 assert len(json.loads(helper(path,'tile',Z,2,2).stdout)['features'])==5,'raw PBF should decode'
 assert helper(path,'tile',Z,2,Y).returncode!=0,'corrupt bytes must fail'
 bad=work/'view.mbtiles'
 with sqlite3.connect(bad) as db:db.executescript('CREATE TABLE metadata(name,value);CREATE TABLE storage(zoom_level,tile_column,tile_row,tile_data);CREATE VIEW tiles AS SELECT * FROM storage;')
 assert helper(bad,'inspect').returncode!=0
 unindexed=work/'unindexed.mbtiles'
 with sqlite3.connect(unindexed) as db:db.executescript('CREATE TABLE metadata(name,value);CREATE TABLE tiles(zoom_level,tile_column,tile_row,tile_data);')
 assert helper(unindexed,'inspect').returncode!=0
 # Strict malformed MVT command/ring/attribute checks on disposable archive.
 for name,blob in [('bad_command',msg(3,layer('selected',[vi(3,1)+packed(4,[8])]))),('bad_tags',msg(3,layer('selected',[feature(1,[[(100,100)]],[999,0])]))),('bad_hole',msg(3,layer('selected',[feature(3,[[(256,256),(256,1024),(1024,1024),(1024,256)]],[0,0])]))),('gzip_tail',gzip.compress(fixture_blob())+b'extra')]:
  variant=work/(name+'.mbtiles');make_archive(variant)
  with sqlite3.connect(variant) as db:db.execute('UPDATE tiles SET tile_data=? WHERE zoom_level=? AND tile_column=? AND tile_row=?',(blob,Z,X,2))
  assert helper(variant,'tile',Z,X,Y).returncode!=0,name
 normalized=work/'normalized.mbtiles';make_normalized(normalized,path)
 # Missing image references and oversized IDs must fail at tile read, not
 # become empty tiles. Invalid index/view schemas fail closed on open.
 import shutil
 for name in ['broken_reference','long_id','unsafe_index','unsafe_view','invalid_zoom','invalid_bounds','view_ignored']:
  variant=work/(name+'.mbtiles');shutil.copyfile(normalized,variant)
  with sqlite3.connect(variant) as db:
   if name=='broken_reference':db.execute("UPDATE map SET tile_id='missing' WHERE tile_column=1 AND tile_row=2")
   elif name=='long_id':
    old,blob=db.execute('SELECT i.tile_id,i.tile_data FROM map m JOIN images i USING(tile_id) WHERE tile_column=1 AND tile_row=2').fetchone()
    db.execute('INSERT INTO images VALUES(?,?)',('a'*257,blob));db.execute('UPDATE map SET tile_id=? WHERE tile_id=?',('a'*257,old))
   elif name=='unsafe_index':
    db.executescript('ALTER TABLE images RENAME TO old_images;CREATE TABLE images(tile_id TEXT,tile_data BLOB);INSERT INTO images SELECT * FROM old_images;DROP TABLE old_images;')
   elif name=='unsafe_view':db.execute('CREATE VIEW more AS SELECT 1')
   elif name=='invalid_zoom':db.execute("INSERT INTO metadata VALUES('minzoom','invalid')")
   elif name=='invalid_bounds':db.execute("UPDATE metadata SET value='90,0,-90,10' WHERE name='bounds'")
   elif name=='view_ignored':db.executescript("DROP VIEW tiles;CREATE VIEW tiles AS SELECT 999 AS zoom_level,999 AS tile_column,999 AS tile_row,x'00' AS tile_data;")
 return path

def run_native(binary,work):
 path=helper_checks(work);a,b,c,d=bbox(Z,X,Y)
 # Independent old helper oracle: equivalent local vector features, same Rust
 # renderer, no helper process in the native tile path.
 legacy=json.loads(helper(path,'tile',Z,X,Y).stdout)
 legacy['features']=[f for f in legacy['features'] if f['properties'].get('kind')=='keep']
 (work/'legacy.geojson').write_text(json.dumps(legacy))
 xyz_path=work/'native_xyz.mbtiles';make_archive(xyz_path)
 with sqlite3.connect(xyz_path) as db:
  db.execute("INSERT INTO metadata VALUES('scheme','xyz')")
  db.execute("DELETE FROM tiles")
  db.execute("INSERT INTO tiles VALUES(?,?,?,?)",(Z,X,Y,gzip.compress(fixture_blob())))

 Image.new('RGB',(16,16),(237,226,210)).save(work/'background.png')
 subprocess.run(['gdal_translate','-q','-of','GTiff','-a_srs','EPSG:3857','-a_ullr',str(a),str(d),str(c),str(b),str(work/'background.png'),str(work/'background.tif')],check=True)
 style={'fill':[0,1,0,1],'stroke':[0,0,1,1],'width':3,'point':[1,0,0,1],'radius':6,'generalize':False}
 cfg={'renderer':'cpu','layers':[{'id':'background','title':'Ground','kind':'raster','path':'background.tif'},{'id':'mvt','title':'Configured native MVT','kind':'vector','path':path.name,'vector_mbtiles':{'layer':'selected','fields':['kind','rank'],'filter':{'op':'eq','column':'kind','value':'keep'}},'style':style}]}
 cfg['layers'] += [
  {'id':'legacy-oracle','title':'Legacy decode oracle','kind':'geojson','path':'legacy.geojson','style':style},
  {**cfg['layers'][1],'id':'mvt-xyz','title':'Explicit XYZ','path':xyz_path.name},
  {**cfg['layers'][1],'id':'mvt-normalized','title':'External normalized MBTiles','path':'normalized.mbtiles'},
  {**cfg['layers'][1],'id':'mvt-view-ignored','title':'Physical tables only','path':'view_ignored.mbtiles'},
  {**cfg['layers'][1],'id':'mvt-broken-reference','title':'Broken image reference','path':'broken_reference.mbtiles'},
  {**cfg['layers'][1],'id':'mvt-long-id','title':'Invalid tile ID','path':'long_id.mbtiles'}]
 (work/'config.json').write_text(json.dumps(cfg))
 trace=None
 if os.getenv('RUSTMAP_MBTILES_TRACE')=='1':
  trace=work/'native-exec.trace';wrapper=work/'trace-native-server'
  wrapper.write_text('#!/bin/sh\nexec strace -f --kill-on-exit -e trace=execve -o '+shlex.quote(str(trace))+' '+shlex.quote(str(binary))+' "$@"\n')
  wrapper.chmod(0o755);binary=wrapper
 immutable_files={p:hashlib.sha256(p.read_bytes()).digest() for p in work.glob('*.mbtiles')}
 server=Native(binary,work,work/'server.log',work/'projects',extra_env={'MAP_PROJECT_EDITABLE_SOURCE_ZOOM':'1','MAP_POSTGIS_PARENT_ZOOM':'2','MAP_POSTGIS_PARENT_TTL_SECS':'300','MAP_POSTGIS_PARENT_DISK_DIR':str(work/'parent-cache'),'MAP_POSTGIS_QUERY_CACHE_EPOCH':'native-mbt-local'})
 try:
  layers=server.json('/layers');v=next(l for l in layers if l['id']=='mvt');assert v['vector_tile_layer']=='selected' and v['vector_tile_fields']=={'kind':'String','rank':'Number'} and v['min_zoom']==2 and v['max_zoom']==2 and not v['mvt_eligible'] and not v['queryable']
  native=server.get(f'/tiles/mvt/{Z}/{X}/{Y}.png')[0];im=Image.open(io.BytesIO(native)).convert('RGBA')
  old=Image.open(io.BytesIO(server.get(f'/tiles/legacy-oracle/{Z}/{X}/{Y}.png')[0])).convert('RGBA')
  explicit_xyz=Image.open(io.BytesIO(server.get(f'/tiles/mvt-xyz/{Z}/{X}/{Y}.png')[0])).convert('RGBA')
  assert im.tobytes()==old.tobytes()==explicit_xyz.tobytes(),'native/TMS, explicit XYZ and previous-helper raster pixels must match exactly'
  for id in ['mvt-normalized','mvt-view-ignored']:
   external=Image.open(io.BytesIO(server.get(f'/tiles/{id}/{Z}/{X}/{Y}.png')[0])).convert('RGBA')
   assert external.tobytes()==im.tobytes(),id
   m=next(l for l in layers if l['id']==id)
   assert m['vector_tile_native_zoom']==[2,2] and m['vector_tile_bounds']==[-90,-66,90,66],m
  for id in ['mvt-broken-reference','mvt-long-id']:
   assert server.call(f'/composite/{Z}/{X}/{Y}.png',{'layers':[{'id':id}],'renderer':'cpu','recover_sources':True},'POST')[0]>=400,id
  print('MBTILES_EXTERNAL_NORMALIZED_PNG_EXACT_PASS flat, normalized, ignored view; native zoom and bounds; broken ID/image fails')
  print('MBTILES_LEGACY_PNG_EXACT_PASS on full 256px RGBA')
  assert im.getpixel((175,50))[:3]==(255,0,0),'actual point symbol'
  assert im.getpixel((75,150))[:3]==(0,0,255),'actual line symbol'
  assert im.getpixel((80,45))[:3]==(0,255,0),'actual polygon fill'
  assert im.getpixel((45,45))[3]==0,'hole must remain transparent'
  assert im.getpixel((219,219))[3]==0,'filtered point must not draw'
  assert im.getpixel((219,50))[3]==0,'unselected layer must not draw'
  assert im.getpixel((175,175))[:3]==(255,0,0),'typed low-rank reference'
  mixed=server.get(xyz(['background','mvt'],Z,X,Y),'MISS')[0];mix=Image.open(io.BytesIO(mixed)).convert('RGBA')
  assert server.get(xyz(['background','mvt'],Z,X,Y),'HIT')[0]==mixed
  parent=server.json('/healthz')['postgis_query_cache']['parent'];assert parent['enabled'] and parent['disk']['available'] and parent['loads_started']==0 and parent['disk']['entries']==0,parent
  assert mix.getpixel((45,45))[:3]==(237,226,210) and mix.getpixel((175,50))[:3]==(255,0,0),'raster and vector must share one composite PNG'
  wms_data=server.get(wms(['background','mvt'],Z,X,Y))[0];assert Image.open(io.BytesIO(wms_data)).convert('RGBA').tobytes()==mix.tobytes(),'native WMS one-tile parity'
  # Draft style changes act on actual geometry, never prepainted pixels.
  new={**style,'point':[1,0,1,1]}
  code,h,data,_=server.call(f'/composite/{Z}/{X}/{Y}.png',{'layers':[{'id':'mvt','style':new}],'renderer':'cpu'},'POST');assert code==200 and Image.open(io.BytesIO(data)).convert('RGBA').getpixel((175,50))[:3]==(255,0,255)
  empty=server.get(f'/tiles/mvt/{Z}/{X}/2.png')[0];assert Image.open(io.BytesIO(empty)).convert('RGBA').getchannel('A').getextrema()==(0,0)
  assert server.call(f'/composite/{Z}/2/{Y}.png',{'layers':[{'id':'mvt'}],'renderer':'cpu','recover_sources':True},'POST')[0]>=400,'corrupt untyped failure must not masquerade as partial success'
  assert server.call(meta(['mvt'],Z,0,0))[0]>=400
  p='/api/projects/native-mvt';server.json(p,{'title':'Vector tile project','clone_configured':False},'POST')
  draft={'title':'Vector tile project','sources':[{'kind':'configured','id':'mvt-source','layer_id':'mvt'}],'nodes':[{'kind':'layer','id':'selected','title':'Filtered points','source_id':'mvt-source','style':new,'visible':True,'opacity':1,'min_zoom':2,'max_zoom':2,'filter':{'op':'gte','column':'rank','value':2}}]}
  server.json(p,draft,'PUT')
  available=server.json(p+'/available-sources')['configured'];fixed=next(l for l in available if l['id']=='mvt')
  assert fixed['project_zoom_bounds']==[2,2],fixed
  draft['nodes'][0]['min_zoom']=1
  assert server.call(p,draft,'PUT')[0]>=400,'actual native tile zoom limit remains mandatory'
  draft['nodes'][0]['min_zoom']=2
  scope=server.get(p+xyz(['selected'],Z,X,Y))[0];s=Image.open(io.BytesIO(scope)).convert('RGBA');assert s.getpixel((175,50))[:3]==(255,0,255) and s.getpixel((175,175))[3]==0
  draft['nodes'][0]['filter']={'op':'eq','column':'secret','value':'never expose secret'};assert server.call(p,draft,'PUT')[0]>=400,'unselected attribute filter must fail'
  print('VECTOR MBTILES PASS: read-only indexed native gzip/raw PBF, TMS inversion, selected scalar fields/typed filter, point/line/polygon/hole, exact WMS+XYZ raster composition, live style preview, project inheritance, missing/corrupt, strict meta; parent opt-in does not mix local vector/raster with raw PostGIS or bypass their PNG cache')
 finally:server.close()
 for p, digest in immutable_files.items():
  assert hashlib.sha256(p.read_bytes()).digest()==digest,p.name
  assert not any(pathlib.Path(str(p)+suffix).exists() for suffix in ['-wal','-shm','-journal']),p.name
 print('MBTILES_EXTERNAL_ARCHIVES_IMMUTABLE_PASS original bytes and sidecars')
 if trace is not None:
  commands=trace.read_text(errors='replace').splitlines()
  assert commands and not any('execve(' in line and ('python3' in line or 'vector_mbtiles.py' in line) for line in commands),commands
  print('MBTILES_NATIVE_NO_PYTHON_PROCESS_PASS')

def run_registry(binary,work):
 import shutil
 archive_dir=work/'registered';archive_dir.mkdir()
 flat=work/'registry-flat.mbtiles';make_archive(flat)
 external=archive_dir/'ready.mbtiles';make_normalized(external,flat)
 original=hashlib.sha256(external.read_bytes()).digest()
 # Local directory scan admits physical files only; invalid and symlinked
 # databases must not become selectable sources.
 (archive_dir/'invalid.mbtiles').write_bytes(b'invalid')
 try:(archive_dir/'link.mbtiles').symlink_to(flat)
 except OSError:pass # Windows may prohibit symlink creation without developer mode.
 (work/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[]}))
 env={'MAP_EXTERNAL_MBTILES_DIR':str(archive_dir),'MAP_PROJECT_EDITABLE_SOURCE_ZOOM':'1','MAP_MVT_ENABLE':'1','MAP_MVT_AGGREGATE_FIELDS_JSON':json.dumps({'project/ready-archive/paint':['rank','missing']})}
 traces=[]
 def launch(log):
  executable=binary
  if os.getenv('RUSTMAP_MBTILES_TRACE')=='1':
   from aggregate_mvt_http_smoke import trace_wrapper
   executable,trace=trace_wrapper(binary,work,log+'-external-pbf');traces.append(trace)
  return Native(executable,work,work/log,work/'projects-registry',extra_env=env)
 def verify_catalog(server):
  root=server.json('/layers');assert len(root)==2 and all(l['external_mbtiles'] and not l['visible'] for l in root),root
  layer=next(l for l in root if l['vector_tile_layer']=='selected')
  assert layer['vector_tile_native_zoom']==[2,2] and layer['vector_tile_bounds']==[-90,-66,90,66]
  assert layer['vector_tile_fields']=={'kind':'String','rank':'Number','secret':'String'}
  assert 'ready.mbtiles' not in layer['id'] and str(archive_dir) not in json.dumps(root)
  return layer
 server=launch('registry.log')
 try:
  layer=verify_catalog(server);alias=layer['id'];p='/api/projects/ready-archive'
  server.json(p,{'title':'Ready MBTiles','clone_configured':True},'POST')
  project=server.json(p);draft=project['active']
  assert not draft['sources'] and not draft['nodes'],project
  available=server.json(p+'/available-sources')['configured'];assert any(l['id']==alias and l['external_mbtiles'] for l in available)
  style={'fill':[0,1,0,1],'stroke':[0,0,1,1],'width':3,'point':[1,0,0,1],'radius':6,'generalize':False}
  draft={'title':'Ready archive','sources':[{'kind':'configured','id':'ready','layer_id':alias}],'nodes':[{'kind':'layer','id':'paint','title':'Paint','source_id':'ready','style':style,'visible':True,'opacity':1,'min_zoom':2,'max_zoom':2,'filter':{'op':'eq','column':'kind','value':'keep'}}]}
  server.json(p,draft,'PUT')
  path=p+xyz(['paint'],Z,X,Y)
  png1=server.get(path,'MISS')[0];assert server.get(path,'HIT')[0]==png1
  im=Image.open(io.BytesIO(png1)).convert('RGBA');assert im.getpixel((175,50))[:3]==(255,0,0) and im.getpixel((45,45))[3]==0
  tile=p+f'/tiles/paint/{Z}/{X}/{Y}.png';assert server.get(tile)[0]
  # Ready external archive supplies the same native geometry directly to
  # the aggregate MapLibre encoder; the independent parser is test-only.
  from aggregate_mvt_http_smoke import ns,layer_names,name
  layers=server.json(p+'/layers');assert layers[0]['mvt_eligible'] and layers[0]['aggregate_mvt_eligible'],layers
  aggregate=p+f'/mvt-composite/{Z}/{X}/{Y}.pbf?layers=paint'
  single=p+f'/mvt/paint/{Z}/{X}/{Y}.pbf'
  tilejson=p+'/mvt-tilejson/paint'
  pbf=server.get(aggregate)[0];one=server.get(single)[0]
  assert layer_names(pbf)==[name('paint')] and layer_names(one)==['data']
  assert b'never expose secret' not in pbf and b'secret' not in pbf and b'kind' not in pbf
  assert b'never expose secret' not in one and b'rank' not in one
  decoded=ns['decode'](pbf,name('paint'),{'rank':'Number'},Z,X,Y)
  individual=ns['decode'](one,'data',{},Z,X,Y)
  assert len(decoded['features'])==len(individual['features'])==4 and all(set(f['properties'])=={'rank'} for f in decoded['features'])
  assert sorted(f['properties']['rank'] for f in decoded['features'])==[1,3,3,3]
  assert all(f['properties']=={} for f in individual['features'])
  assert [f['geometry'] for f in decoded['features']]==[f['geometry'] for f in individual['features']]
  assert len(next(f for f in decoded['features'] if f['geometry']['type']=='Polygon')['geometry']['coordinates'])==2
  info=server.json(tilejson);assert info['scheme']=='xyz' and info['format']=='pbf' and info['tileSize']==256 and info['minzoom']==info['maxzoom']==2 and info['bounds']==[-90,-66,90,66] and info['vector_layers']==[{'id':'data','fields':{},'minzoom':2,'maxzoom':2}],info
  assert info['tiles']==[server.base+p+'/mvt/paint/{z}/{x}/{y}.pbf']
  assert server.get(p+'/mvt/paint/3/2/2.pbf')[0]==b''
  empty=server.get(p+'/mvt-composite/3/2/2.pbf?layers=paint')[0]
  assert ns['decode'](empty,name('paint'),{},3,2,2)['features']==[]
  # An explicitly allowed numeric field cannot unlock other fields or the
  # whole archive in another project; no protected source SQL is configured.
  other='/api/projects/other';server.json(other,{'title':'Other','clone_configured':False},'POST');server.json(other,draft,'PUT')
  other_pbf=server.get(other+f'/mvt-composite/{Z}/{X}/{Y}.pbf?layers=paint')[0]
  assert all(f['properties']=={} for f in ns['decode'](other_pbf,name('paint'),{},Z,X,Y)['features'])
  assert b'rank' not in other_pbf
  print('MBTILES_NATIVE_MAPLIBRE_PBF_PASS scoped typed whitelist, no raw IDs/fields, exact filtered features/hole, native TileJSON and explicit off-zoom empty')
  # Mutate only mtime on an already cached fixture. The original bytes
  # stay intact; both composite and layer caches must refuse stale pixels.
  stat=external.stat();os.utime(external,ns=(stat.st_atime_ns,stat.st_mtime_ns+2_000_000_000))
  for endpoint in [path,tile,aggregate,single,tilejson]:
   code,h,body,_=server.call(endpoint);assert code>=400,(endpoint,code,h,body[:300])
 finally:server.close()
 assert hashlib.sha256(external.read_bytes()).digest()==original
 server=launch('registry-restart.log')
 try:
  assert verify_catalog(server)['id']==alias
  assert server.get(path)[0]==png1 and server.get(aggregate)[0]==pbf and server.get(single)[0]==one
 finally:server.close()
 assert not any(pathlib.Path(str(external)+suffix).exists() for suffix in ['-wal','-shm','-journal'])
 oracle=work/'decoded';oracle.mkdir();(oracle/'decoded.geojson').write_text(json.dumps(decoded))
 (oracle/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[{'id':'paint','title':'Decoded PBF','kind':'geojson','path':'decoded.geojson','style':style}]}))
 independent=Native(binary,oracle,work/'decoded.log')
 try:
  actual=Image.open(io.BytesIO(independent.get(xyz(['paint'],Z,X,Y))[0])).convert('RGBA')
  assert actual.tobytes()==im.tobytes(),'actual delivered PBF roundtrip PNG differs'
 finally:independent.close()
 print('MBTILES_PBF_RGBA_EXACT_PASS full 256px independently decoded PBF versus native archive rendering')
 for trace in traces:
  from aggregate_mvt_http_smoke import assert_no_child
  assert_no_child(binary,trace)
 if traces:print('MBTILES_EXTERNAL_PBF_NO_CHILD_PROCESS_PASS')
 print('MBTILES_MOUNTED_REGISTRY_PASS physical-only, all typed layers discovered, hidden default, project explicit alias/filter, warm PNG, revision refusal, stable restart, immutable original')

if __name__=='__main__':
 with tempfile.TemporaryDirectory() as work:
  path=pathlib.Path(work)
  if len(sys.argv)>1:
   binary=pathlib.Path(sys.argv[1]).resolve();run_native(binary,path)
   registry=path/'registry';registry.mkdir();run_registry(binary,registry)
  else:helper_checks(path);print('VECTOR MBTILES HELPER PASS')
