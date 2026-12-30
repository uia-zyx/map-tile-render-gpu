#!/usr/bin/env python3
"""Actual native saved managed Point profile on disposable PostGIS.

Independent original WKB reference RGBA from tegola_point_exact Rust test.
The local fixture seeds actual compiler-derived PostGIS MVT and strict
offline proof; hosted Go producer protocol is independently covered by the
existing shared tests. No fake tile data or SQL fallback, no MapLibre
original-coordinate claim.
"""
import gzip,hashlib,io,json,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();container=sys.argv[2];reference=pathlib.Path(sys.argv[3]).resolve()
database=sys.argv[4] if len(sys.argv)>4 else 'map_test'
admin=os.environ.get('TEGOLA_TEST_ADMIN','postgres')
generation='abcdef0123456789';schema='map_region_'+generation;project='exact-point-live';prefix='/api/projects/'+project
points=[('North tree',250.371,44.183,10),('South tree',253.662,45.227,10),('Seam east',258.139,44.619,10),('Seam west',246.752,47.606,10),('Courtyard',78.247,128.412,6),('East square',392.582,181.759,7),('Western edge',-18.282,215.883,8),('Far right',657.361,201.811,9),('Outside label',-99.116,98.368,10),('Border glyph',256.149,244.371,10),('Border rival',255.631,243.918,10),('Far outside northwest',-2500.125,-2500.375,1),('Far outside southeast',2500.125,2500.375,1)]
eps=20037508.342789244
def sql(q):
 return subprocess.check_output((['docker','exec',container] if container!='local' else [])+['psql','-XqAt','-v','ON_ERROR_STOP=1','-U',admin,'-d',database,'-c',q],text=True).strip()
def count():
 return sql("""SELECT coalesce(sum(calls) FILTER (WHERE query ILIKE '%ST_AsMVT%'),0),coalesce(sum(calls) FILTER (WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED'),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader')""")
def point_style(mode):
 style={'generalize':True,'fill':[0,0,0,0],'stroke':[0,0,0,0],'width':0,'point':[.8,.18,.15,1],'radius':6,
        'point_declutter':{'priority_field':'rank','min_zoom':0,'max_zoom':22}}
 if mode!='marker':
  style['label']={'field':'name','placement':'point','size':15,'halo_width':1,'color':[.05,.07,.8,1],'halo':[1,1,1,1],'priority_field':'rank','min_zoom':0,'max_zoom':22}
 if mode=='historical':style.update(civil_symbols=True,civil_symbols_historical=True,civil_symbols_monochrome=True,civil_symbols_fallback=False)
 return style
values=','.join(f"('{i}', '{name}',{x},{y},{rank})" for i,(name,x,y,rank) in enumerate(points))
# Dedicated immutable schema, never an actual user schema.
sql(f"""CREATE SCHEMA {schema};
CREATE TABLE {schema}.planet_osm_point (id text NOT NULL,name text NOT NULL,kind text NOT NULL,category text NOT NULL,tags jsonb NOT NULL,label_priority integer NOT NULL,rank integer NOT NULL,overview text NOT NULL,way geometry(Point,3857) NOT NULL);
WITH p(id,name,x,y,rank) AS(VALUES {values}),e AS(SELECT ST_TileEnvelope(22,1280255,1280128) box)
INSERT INTO {schema}.planet_osm_point SELECT id,name,'natural','tree','{{"natural":"tree"}}'::jsonb,rank,rank,'no',ST_SetSRID(ST_MakePoint(ST_XMin(box)+x*(ST_XMax(box)-ST_XMin(box))/256.0,ST_YMax(box)-y*(ST_YMax(box)-ST_YMin(box))/256.0),3857) FROM p CROSS JOIN e;
CREATE INDEX ON {schema}.planet_osm_point USING gist(way);GRANT USAGE ON SCHEMA {schema} TO map_reader;GRANT SELECT ON ALL TABLES IN SCHEMA {schema} TO map_reader""")
try:
 with tempfile.TemporaryDirectory() as td:
  root=pathlib.Path(td)
  for n in ('projects','export','cache','ipc','png','generations'):(root/n).mkdir(mode=0o700)
  gen=root/'generations'/generation;gen.mkdir(mode=0o700);pointer=root/'generations'/'active';pointer.write_text(generation)
  # Exact source extent from disposable native fixture, mimics the actual
  # importer manifest/provenance; selected override is deliberately unrelated.
  bbox=json.loads(sql(f"SELECT json_build_array(min(ST_X(ST_Transform(way,4326))),min(ST_Y(ST_Transform(way,4326))),max(ST_X(ST_Transform(way,4326))),max(ST_Y(ST_Transform(way,4326)))) FROM {schema}.planet_osm_point"))
  digest='c'*64
  source={'source_id':'regional','sha256':digest,'actual_node_bbox':bbox,'selected_render_bbox':[1,1,2,2],'import_method':'osm2pgsql 2.1.1 Flex / PostGIS (direct three tables)'}
  manifest={'generation':generation,'render_mode':'direct','snapshot':{'sha256':digest,'actual_node_bbox':bbox},'inventory':{'relations':[[schema,'planet_osm_point','r']]}}
  (gen/'source.json').write_text(json.dumps(source));(gen/'manifest.json').write_text(json.dumps(manifest))
  cfg={'renderer':'cpu','layers':[],'catalog':{'sources':[{'id':'regional','title':'Managed fixture','dsn_env':'MAP_REGION_DSN','tables':[{'id':'points','schema':schema,'table':'planet_osm_point','geometry_column':'way'}]}]}}
  # Trivial static non-point source keeps startup valid on every hosting path.
  (root/'paper.geojson').write_text('{"type":"FeatureCollection","features":[]}')
  cfg['layers']=[{'id':'paper','title':'Paper','kind':'geojson','path':str(root/'paper.geojson'),'style':{'generalize':False,'fill':[0,0,0,0],'width':0}}]
  (root/'config.json').write_text(json.dumps(cfg))
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
  env.update(MAP_CONFIG=str(root/'config.json'),MAP_REGION_DSN=env['MAP_TILE_TEST_POSTGIS_DSN'],MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_EPOCH='exact-point-live-fixture-v1',MAP_DISK_TILE_CACHE_DIR=str(root/'png'),MAP_DISK_TILE_CACHE_MAX_MIB='256',MAP_DISK_TILE_CACHE_RESERVE_MIB='0',MAP_DISK_TILE_CACHE_TTL_SECS='3600',MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),MAP_TEGOLA_ACTIVATION='1',MAP_TEGOLA_GROUP_CACHE='0',MAP_TEGOLA_EXACT_POINT_PREVIEW='1',MAP_POSTGIS_FINAL_STATIC_GENERATION=generation,MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_SHEET_SOURCE_PROVENANCE=str(gen/'source.json'),MAP_SHEET_PROVENANCE_SHA256=digest,MAP_MVT_ENABLE='1',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
  helper=os.environ.get('RUSTMAP_TEGOLA_TEST_HELPER')
  if helper:env['MAP_TEGOLA_IPC_BINARY']=str(pathlib.Path(helper).resolve())
  def call(path,body=None,method=None):
   rq=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'})
   try:r=urllib.request.urlopen(rq,timeout=120)
   except urllib.error.HTTPError as e:r=e
   with r:return r.status,r.headers,r.read()
  def js(path,body=None,method=None):
   code,h,raw=call(path,body,method);assert code==200,(path,code,raw[:2000]);return json.loads(raw)
  def image(path,body):
   code,h,raw=call(path,body,'POST');assert code==200 and h.get('X-Map-Partial')!='true',(path,code,raw[:1200]);im=Image.open(io.BytesIO(raw)).convert('RGBA');assert im.size==(256,256);return im,raw,h
  def seed(map_id,generation_manifest,z,x,y,corrupt=False):
   e=f'ST_TileEnvelope({z},{x},{y})';step=2*eps/2**z/256;raw=b''
   for g in generation_manifest['source_manifest']['layers']:
    q=g['sql'].replace('!Z!',str(z)).replace('!X!',str(x)).replace('!Y!',str(y)).replace('!BBOX!',e).replace('!PIXEL_WIDTH!',str(step))
    assert '!' not in q and all(c.isalnum() or c=='_' for c in g['name'])
    raw+=bytes.fromhex(sql(f"SELECT encode(ST_AsMVT(q,'{g['name']}',4096,'geom',NULL),'hex') FROM ({q}) q"))
   if corrupt:
    assert b'rmspt1:' in raw;raw=raw.replace(b'rmspt1:',b'rmspt2:',1)
   raw=gzip.compress(raw,mtime=0);assert len(raw)>20
   f=root/'cache'/map_id/str(z)/str(x)/str(y);f.parent.mkdir(parents=True,exist_ok=True);f.write_bytes(raw)
   f.with_name(f.name+'.rms-proof.json').write_text(json.dumps({'format':'rms-tegola-proof-v1','map':map_id,'key':f'{map_id}/{z}/{x}/{y}','z':z,'x':x,'y':y,'bytes':len(raw),'sha256':hashlib.sha256(raw).hexdigest(),'validation_profile':'rust-native-mvt-v1'}))
   return f
  with (root/'server.log').open('a') as log:
   def boot():
    p=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
    for _ in range(250):
     try:
      if call('/healthz')[0]==200:return p
     except OSError:pass
     if p.poll() is not None:break
     time.sleep(.1)
    if p.poll() is None:p.terminate();p.wait(10)
    raise AssertionError('renderer readiness')
   def stop(p):p.terminate();p.wait(20)
   server=boot()
   try:
    js(prefix,{'title':'Exact point profile','clone_configured':False},'POST')
    sources=[{'kind':'catalog','id':'points','source_id':'regional','table_id':'points'}]
    def layer(id,mode,visible=True,filter=None):
     l={'kind':'layer','id':id,'title':id,'source_id':'points','style':point_style(mode),'min_zoom':1,'max_zoom':22,'visible':visible}
     if filter:l['filter']=filter
     return l
    draft={'title':'Exact point profile','sources':sources,'nodes':[layer('points','marker_and_label'),layer('historic','historical'),layer('absent','marker',True,{'op':'eq','column':'category','value':'nonexistent'})]}
    rev=js(prefix,draft,'PUT')['revision'];plan=js(prefix+'/tegola/prepare',{'revision':rev,'cache_maxzoom':22},'POST')
    assert plan['compile_ready'] and plan['query_groups']==1 and plan['postgis_leaves']==3,plan
    assert {v['reason'] for v in plan['native_fidelity_issues']}=={'exact_point_coordinate_preview'},plan
    map_id=plan['map'];bundle=root/'export'/project/map_id;meta=json.loads((bundle/'export.json').read_text())
    group=meta['source_manifest']['layers'][0];assert group['native_point_coordinates']=='rmspt1' and group['native_point_domain']['bounds']==bbox and len(group['members'])==2 and '__rms_point_coordinates' in group['fields']
    bindings=json.loads((bundle/'bindings'/f'{rev}.json').read_text());assert all(v['overlay_profile']=='exact_point' for v in bindings['leaves'].values())
    keys=[(17,40007,40004),(17,40008,40004),(1,0,0),(0,0,0)]
    seed(map_id,meta,*keys[0],corrupt=True)
    before=count()
    code,_,data=call(prefix+'/tegola/activate',{'revision':rev,'cache_maxzoom':22,'probe':list(keys[0]),'allow_quantized_preview':True,'offline_only':True},'POST')
    assert code>=400 and not (root/'export'/project/'active.json').exists(),(code,data)
    for key in keys:seed(map_id,meta,*key)
    assert count()==before
    act=js(prefix+'/tegola/activate',{'revision':rev,'cache_maxzoom':22,'probe':list(keys[0]),'allow_quantized_preview':True,'offline_only':True},'POST')
    assert act['active'] and act['offline_only']
    actual={}
    for x in (1280255,1280256):
     for leaf,mode in [('points','marker_and_label'),('historic','historical')]:
      im,raw,h=image(prefix+f'/composite/22/{x}/1280128.png',{'layers':[{'id':leaf}],'renderer':'cpu','buffer':4})
      expected=(reference/f'expected-{x}-{mode}.rgba').read_bytes()
      assert im.tobytes()==expected,(x,leaf,'exact point native marker/label RGBA differs from independent original WKB')
      actual[(x,leaf)]=raw
     # The absent leaf alone has only an ordinary decluttered circle.
     # Its query padding remains 320px, not the broad historical/text halo
     # 1200px. At these edge targets z20 cannot cover 320px, z19 can.
     # A missing offline exact source is *not* an empty membership.
     absent_path=prefix+f'/composite/22/{x}/1280128.png'
     absent_body={'layers':[{'id':'absent'}],'renderer':'cpu'}
     absent_key=(19,x>>3,1280128>>3)
     missing=call(absent_path,absent_body,'POST')
     assert missing[0]==503 and json.loads(missing[2])['code']=='tegola_source_unavailable',missing
     assert not (root/'cache'/map_id/str(absent_key[0])/str(absent_key[1])/str(absent_key[2])).exists()
     seed(map_id,meta,*absent_key)
     im,_,_=image(absent_path,absent_body)
     assert im.getchannel('A').getbbox() is None,'unselected membership painted'
    for x,y in [(0,0),(0,1)]:
     im,_,_=image(prefix+f'/composite/1/{x}/{y}.png',{'layers':[{'id':'points'}],'renderer':'cpu'})
     if y==0:assert im.getchannel('A').getbbox()
    assert count()==before and not any((root/'ipc').iterdir())
    assert not (root/'cache'/map_id/'22').exists(),'exact Point composite unnecessarily read fine physical source'
    # Native-only unsupported paint is explicit; never claim identical raw
    # MapLibre styling or original-coordinate rendering in the browser.
    code,_,_=call(prefix+'/tegola/style.json?'+urllib.parse.urlencode({'map':map_id,'rev':rev}));assert code>=400
    stop(server);server=boot()
    for (x,leaf),raw in actual.items():
     _,again,h=image(prefix+f'/composite/22/{x}/1280128.png',{'layers':[{'id':leaf}],'renderer':'cpu','buffer':4})
     assert again==raw and h.get('X-Map-Cache')=='HIT'
    assert count()==before and not any((root/'ipc').iterdir())
    print('TEGOLA_EXACT_POINT_OFFLINE_HTTP_PASS actual saved managed compiler single group, strict corrupt rejection before pointer, adjacent z22 native WKB exact historic/labels, empty membership, z1 attested coverage, no fine keys/SQL/IPC, restart HIT')
    # Basic MapLibre-compatible point style uses exactly the same raw
    # standard PBF geometry as native exact profile, not the native restored
    # coordinate transport in browser geometry. Hosted fixture exercises
    # the actual persistent Go producer cold/warm; local remains offline.
    basic='/api/projects/exact-point-basic'
    js(basic,{'title':'Basic exact Point source','clone_configured':False},'POST')
    basic_style={'generalize':False,'fill':[0,0,0,0],'stroke':[0,0,0,0],'width':0,'point':[.8,.18,.15,1],'radius':6}
    basic_draft={'title':'Basic exact Point source','sources':sources,'nodes':[{'kind':'layer','id':'points','title':'Points','source_id':'points','style':basic_style,'min_zoom':1,'max_zoom':22}]}
    basic_rev=js(basic,basic_draft,'PUT')['revision']
    basic_plan=js(basic+'/tegola/prepare',{'revision':basic_rev,'cache_maxzoom':22},'POST')
    assert basic_plan['compile_ready'] and basic_plan['maplibre_style_compatible'] and basic_plan['query_groups']==1,basic_plan
    basic_map=basic_plan['map'];basic_meta=json.loads((root/'export'/'exact-point-basic'/basic_map/'export.json').read_text())
    fine_key=(22,1280255,1280128)
    # A basic centered circle has a proved local collision halo <=64px.
    # The native PNG and PBF at z22 now use the same actual fine key; the
    # lower-z MapLibre request remains independent and genuinely cold.
    if not helper:
     seed(basic_map,basic_meta,*fine_key);seed(basic_map,basic_meta,*keys[0])
    old_count=count()
    act=js(basic+'/tegola/activate',{'revision':basic_rev,'cache_maxzoom':22,'probe':list(fine_key),'allow_quantized_preview':True,'offline_only':not bool(helper)},'POST')
    assert act['active']
    after_probe=count()
    if helper:assert int(after_probe.split('|')[0])-int(old_count.split('|')[0])==1 and after_probe.split('|')[1]==old_count.split('|')[1]
    else:assert after_probe==old_count
    im,_,_=image(basic+'/composite/22/1280255/1280128.png',{'layers':[{'id':'points'}],'renderer':'cpu','buffer':4})
    assert im.getchannel('A').getbbox() and count()==after_probe
    args=urllib.parse.urlencode({'map':basic_map,'rev':basic_rev})
    def raw_tile(key):
     z,x,y=key;code,h,data=call(basic+f'/tegola/tiles/{z}/{x}/{y}.pbf?'+args);assert code==200 and h.get('Content-Encoding')=='gzip',(code,data[:400])
     assert data==(root/'cache'/basic_map/str(z)/str(x)/str(y)).read_bytes()
     return data
    fine_raw=raw_tile(fine_key);assert count()==after_probe
    ancestor_raw=raw_tile(keys[0]);after_fine=count()
    if helper:assert int(after_fine.split('|')[0])-int(after_probe.split('|')[0])==1 and after_fine.split('|')[1]==old_count.split('|')[1]
    else:assert after_fine==old_count
    assert raw_tile(keys[0])==ancestor_raw and raw_tile(fine_key)==fine_raw and count()==after_fine
    style=js(basic+'/tegola/style.json?'+args);tilejson=js(basic+'/tegola/tilejson.json?'+args)
    assert style['metadata']['rustmap:profile']=='quantized MVT' and tilejson['maxzoom']==22 and tilejson['tileSize']==256
    assert all('__rms_point_coordinates' not in layer['fields'] for layer in tilejson['vector_layers']) and b'__rms_point_coordinates' in gzip.decompress(fine_raw)
    assert any(v.get('id')=='points:circle' for v in style['layers'])
    print('TEGOLA_EXACT_POINT_STANDARD_PBF_PASS same verified native fine PNG/PBF key, actual independent coarser MapLibre PBF, warm SQL0, '+('actual Go cold SQL2' if helper else 'offline SQL0')+', raw geometry standard quantized')
    # Existing saved project migration is explicit and atomic. Turning on
    # the new compiler cannot rewrite an already verified old source map.
    stop(server);env.pop('MAP_TEGOLA_EXACT_POINT_PREVIEW');server=boot()
    migrate='/api/projects/point-migration'
    js(migrate,{'title':'Existing Point project','clone_configured':False},'POST')
    old_rev=js(migrate,basic_draft,'PUT')['revision']
    old_plan=js(migrate+'/tegola/prepare',{'revision':old_rev,'cache_maxzoom':14},'POST')
    assert old_plan['compile_ready']
    old_map=old_plan['map'];old_meta=json.loads((root/'export'/'point-migration'/old_map/'export.json').read_text())
    assert 'native_point_coordinates' not in old_meta['source_manifest']['layers'][0]
    old_key=(14,5000,5000)
    # The source seam fixture lies at x14=5000/5001; the actual old
    # probe may be empty but its standard valid proof remains immutable.
    old_key=(14,1280255>>8,1280128>>8)
    old_file=seed(old_map,old_meta,*old_key);old_data=old_file.read_bytes();old_proof=old_file.with_name(old_file.name+'.rms-proof.json').read_bytes()
    assert js(migrate+'/tegola/activate',{'revision':old_rev,'cache_maxzoom':14,'probe':list(old_key),'allow_quantized_preview':True,'offline_only':True},'POST')['active']
    old_pointer=root/'export'/'point-migration'/'active.json';old_pointer_bytes=old_pointer.read_bytes()
    stop(server);env['MAP_TEGOLA_EXACT_POINT_PREVIEW']='1';server=boot()
    status=js(migrate+'/tegola/status');assert status['available'] and status['map']==old_map and old_pointer.read_bytes()==old_pointer_bytes
    new_plan=js(migrate+'/tegola/prepare',{'revision':old_rev,'cache_maxzoom':14},'POST')
    assert new_plan['compile_ready'] and new_plan['map']!=old_map and old_pointer.read_bytes()==old_pointer_bytes
    new_map=new_plan['map'];new_meta=json.loads((root/'export'/'point-migration'/new_map/'export.json').read_text())
    assert new_meta['source_manifest']['layers'][0]['native_point_coordinates']=='rmspt1'
    seed(new_map,new_meta,*old_key)
    migration_before=count()
    assert js(migrate+'/tegola/activate',{'revision':old_rev,'cache_maxzoom':14,'probe':list(old_key),'allow_quantized_preview':True,'offline_only':True},'POST')['active']
    assert json.loads(old_pointer.read_bytes())['map']==new_map and old_file.read_bytes()==old_data and old_file.with_name(old_file.name+'.rms-proof.json').read_bytes()==old_proof and count()==migration_before
    code,_,_=call(migrate+f'/tegola/tiles/{old_key[0]}/{old_key[1]}/{old_key[2]}.pbf?'+urllib.parse.urlencode({'map':old_map,'rev':old_rev}));assert code==409
    print('TEGOLA_EXACT_POINT_EXISTING_PROJECT_MIGRATION_PASS saved revision unchanged, new generation activated only after ready proof, previous cache retained, old vector query fenced, SQL0')


   finally:
    if server.poll() is None:stop(server)
    if sys.exc_info()[0]:print((root/'server.log').read_text()[-16000:],file=sys.stderr)
finally:
 sql(f'DROP SCHEMA {schema} CASCADE')
