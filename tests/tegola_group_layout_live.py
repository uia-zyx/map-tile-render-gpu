#!/usr/bin/env python3
"""Real managed SQL -> canonical Tegola group shards -> native masks/overlays.
No synthetic cache bytes: actual persistent Go helper, strict Rust validation,
real source membership and group proof objects. Separate standard-PBF browser
gate is provided by the producer integration.
"""
import gzip, hashlib, io, json, os, pathlib, socket, subprocess, sys, tempfile, time, math, shutil
from urllib.request import Request, urlopen
from urllib.error import HTTPError
from urllib.parse import urlencode
from PIL import Image
from playwright.sync_api import sync_playwright

binary=pathlib.Path(sys.argv[1]).resolve();helper=pathlib.Path(sys.argv[2]).resolve();container=sys.argv[3]
OUT=pathlib.Path(sys.argv[4]).resolve() if len(sys.argv)>4 else None
ROOT=pathlib.Path(__file__).resolve().parents[1]
generation='f113a5b789abcdef';schema='map_region_'+generation
project='group-layout-native';prefix='/api/projects/'+project
external_schema='rms_layer_fault_fixture'
z,x,y=22,1280255,1280128
def sql(q):
 return subprocess.check_output(['docker','exec',container,'psql','-XqAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','map_test','-c',q],text=True).strip()
def count():
 return int(sql("SELECT coalesce(sum(calls),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query ILIKE '%ST_AsMVT%'"))
# Pixel-aligned polygon boundaries deliberately make the bounded mask sample
# comparison deterministic; independent unquantized edge tests cover arbitrary
# coordinate quantization separately.
sql(f"""CREATE SCHEMA {schema};
CREATE TABLE {schema}.planet_osm_polygon (id text NOT NULL,kind text NOT NULL,category text NOT NULL,tags jsonb NOT NULL,way geometry(Polygon,3857) NOT NULL);
CREATE TABLE {schema}.planet_osm_line (id text NOT NULL,kind text NOT NULL,category text NOT NULL,tags jsonb NOT NULL,way geometry(LineString,3857) NOT NULL);
CREATE TABLE {schema}.planet_osm_point (id text NOT NULL,name text NOT NULL,kind text NOT NULL,category text NOT NULL,tags jsonb NOT NULL,way geometry(Point,3857) NOT NULL);
WITH e AS(SELECT ST_TileEnvelope({z},{x},{y}) b), g AS(SELECT ST_XMin(b) a, ST_YMax(b) d,(ST_XMax(b)-ST_XMin(b))/256. s FROM e)
INSERT INTO {schema}.planet_osm_polygon
SELECT 'include','landuse','urban','{{"map:quarter_class":"noncombustible"}}'::jsonb,ST_MakeEnvelope(a+60*s,d-180*s,a+200*s,d-70*s,3857) FROM g
UNION ALL SELECT 'exclude','landuse','rural','{{"place":"village"}}'::jsonb,ST_MakeEnvelope(a+120*s,d-155*s,a+140*s,d-100*s,3857) FROM g;
WITH e AS(SELECT ST_TileEnvelope({z},{x},{y}) b),g AS(SELECT ST_XMin(b) a,ST_YMax(b) d,(ST_XMax(b)-ST_XMin(b))/256. s FROM e)
INSERT INTO {schema}.planet_osm_line SELECT 'road','road','primary','{{}}'::jsonb,ST_SetSRID(ST_MakeLine(ST_MakePoint(a+10*s,d-128*s),ST_MakePoint(a+245*s,d-128*s)),3857) FROM g;
WITH e AS(SELECT ST_TileEnvelope({z},{x},{y}) b),g AS(SELECT ST_XMin(b) a,ST_YMax(b) d,(ST_XMax(b)-ST_XMin(b))/256. s FROM e)
INSERT INTO {schema}.planet_osm_point SELECT p.id,p.id,'place',p.cat,'{{}}'::jsonb,ST_SetSRID(ST_MakePoint(a+p.x*s,d-p.y*s),3857)
FROM g CROSS JOIN (VALUES ('Town',78.247,35.412,'detail'),('FarNW',-2500.,-2500.,'detail'),('FarSE',2500.,2500.,'detail'),('Overview',110.,40.,'overview')) p(id,x,y,cat);
CREATE INDEX ON {schema}.planet_osm_polygon USING gist(way);CREATE INDEX ON {schema}.planet_osm_line USING gist(way);CREATE INDEX ON {schema}.planet_osm_point USING gist(way);
GRANT USAGE ON SCHEMA {schema} TO map_reader;GRANT SELECT ON ALL TABLES IN SCHEMA {schema} TO map_reader;
CREATE SCHEMA {external_schema};
CREATE TABLE {external_schema}.healthy (geom geometry(Polygon,3857) NOT NULL);
INSERT INTO {external_schema}.healthy SELECT ST_TileEnvelope({z},{x},{y});
CREATE TABLE {external_schema}.denied (geom geometry(Polygon,3857) NOT NULL);
CREATE TABLE {external_schema}.wrong_dimension (geom geometry(PointZ,3857) NOT NULL);
GRANT USAGE ON SCHEMA {external_schema} TO map_reader;
GRANT SELECT ON {external_schema}.healthy,{external_schema}.wrong_dimension TO map_reader;""")
try:
 with tempfile.TemporaryDirectory() as td:
  root=pathlib.Path(td)
  for n in ('projects','export','cache','ipc','png','generations'):(root/n).mkdir(mode=0o700)
  gen=root/'generations'/generation;gen.mkdir(mode=0o700);pointer=root/'generations'/'active';pointer.write_text(generation)
  bbox=json.loads(sql(f"SELECT json_build_array(min(ST_X(ST_Transform(way,4326))),min(ST_Y(ST_Transform(way,4326))),max(ST_X(ST_Transform(way,4326))),max(ST_Y(ST_Transform(way,4326)))) FROM {schema}.planet_osm_point"))
  digest='c'*64
  (gen/'source.json').write_text(json.dumps({'source_id':'regional','sha256':digest,'actual_node_bbox':bbox,'import_method':'osm2pgsql 2.1.1 Flex / PostGIS (direct three tables)'}))
  (gen/'manifest.json').write_text(json.dumps({'generation':generation,'render_mode':'direct','snapshot':{'sha256':digest,'actual_node_bbox':bbox},'inventory':{'relations':[[schema,t,'r'] for t in ('planet_osm_point','planet_osm_line','planet_osm_polygon')]}}))
  tables=[{'id':k,'schema':schema,'table':'planet_osm_'+k,'geometry_column':'way'} for k in ('point','line','polygon')]
  external_tables=[{'id':k,'schema':external_schema,'table':k,'geometry_column':'geom'} for k in ('healthy','missing','denied','wrong_dimension')]
  cfg={'renderer':'cpu','layers':[],'catalog':{'sources':[{'id':'regional','title':'Managed fixture','dsn_env':'MAP_REGION_DSN','tables':tables},{'id':'external','title':'External fixture','dsn_env':'MAP_REGION_DSN','tables':external_tables}]}}
  (root/'paper.geojson').write_text('{"type":"FeatureCollection","features":[]}')
  cfg['layers']=[{'id':'paper','title':'Paper','kind':'geojson','path':str(root/'paper.geojson'),'style':{'generalize':False,'fill':[0,0,0,0],'width':0}}]
  (root/'config.json').write_text(json.dumps(cfg))
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
  env.update(MAP_CONFIG=str(root/'config.json'),MAP_REGION_DSN=env['MAP_TILE_TEST_POSTGIS_DSN'],MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_EPOCH='group-layout-native-v1',MAP_DISK_TILE_CACHE_DIR=str(root/'png'),MAP_DISK_TILE_CACHE_MAX_MIB='256',MAP_DISK_TILE_CACHE_RESERVE_MIB='0',MAP_DISK_TILE_CACHE_TTL_SECS='3600',MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),MAP_TEGOLA_ACTIVATION='1',MAP_TEGOLA_GROUP_CACHE='1',MAP_TEGOLA_IPC_BINARY=str(helper),MAP_TEGOLA_EXACT_POINT_PREVIEW='1',MAP_POSTGIS_FINAL_STATIC_GENERATION=generation,MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_SHEET_SOURCE_PROVENANCE=str(gen/'source.json'),MAP_SHEET_PROVENANCE_SHA256=digest,MAP_MVT_ENABLE='1',MAP_WEB_DIST=str(ROOT/'web/dist'),MAP_TEGOLA_EXTERNAL_REVISIONS_JSON='{"external":"external-fixture-v1"}')
  def call(path,body=None,method=None):
   q=Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'})
   try:r=urlopen(q,timeout=120)
   except HTTPError as e:r=e
   with r:return r.status,r.headers,r.read()
  def js(path,body=None,method=None):
   st,h,raw=call(path,body,method);assert st==200,(path,st,raw[:2000]);return json.loads(raw)
  def png(ids):
   st,h,raw=call(prefix+f'/composite/{z}/{x}/{y}.png',{'layers':[{'id':i} for i in ids],'renderer':'cpu','buffer':4},'POST')
   assert st==200 and h.get('X-Map-Partial')!='true',(st,raw[:1500]);return Image.open(io.BytesIO(raw)).convert('RGBA'),raw
  def boot(log):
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
  with (root/'server.log').open('wb') as log:
   p=boot(log)
   try:
    js(prefix,{'title':'Grouped native mask source','clone_configured':False},'POST')
    base_style={'generalize':False,'fill':[0,0,0,0],'stroke':[0,0,0,0],'width':0,'point':[0,0,0,0],'radius':0}
    # A non-OSM project with real independent registered tables. A missing
    # relation or revoked read permission must not suppress healthy metadata
    # or the subsequent unsupported geometry diagnosis.
    external='/api/projects/layer-preflight-external'
    js(external,{'title':'External source preflight','clone_configured':False},'POST')
    external_ids=('healthy','missing','denied','wrong_dimension')
    lon=(x+.5)/(2**z)*360-180;lat=math.degrees(math.atan(math.sinh(math.pi*(1-2*(y+.5)/(2**z)))))
    ext_draft={'title':'External source preflight','view':{'lon':lon,'lat':lat,'zoom':z},'sources':[{'kind':'catalog','id':k,'source_id':'external','table_id':k} for k in external_ids],'nodes':[
     {'kind':'layer','id':k,'title':k,'source_id':k,'style':{**base_style,'fill':[0,1,1,1]},'min_zoom':0,'max_zoom':22} for k in external_ids]}
    ext_rev=js(external,ext_draft,'PUT')['revision']
    ext_request={'revision':ext_rev,'cache_maxzoom':22}
    ext_count=count();ext_plan=js(external+'/tegola/plan',ext_request,'POST')
    ext_issues={v['id']:v['reason'] for v in ext_plan['issues']}
    assert not ext_plan['compile_ready'] and ext_plan['partial_preview_ready'] and ext_plan['query_groups']==1 and ext_plan['postgis_leaves']==4,ext_plan
    assert ext_issues=={'missing':'catalog_relation_or_geometry_missing','denied':'catalog_permission_denied','wrong_dimension':'unsupported_crs_dimension_or_geometry'},ext_issues
    st,h,raw=call(external+'/tegola/prepare',ext_request,'POST')
    assert st==422 and json.loads(raw)['issues']==ext_plan['issues'] and count()==ext_count,(st,raw[:1000])
    assert not (root/'export'/'layer-preflight-external'/'active.json').exists()
    print('TEGOLA_LAYER_PREFLIGHT_ACTUAL_PASS healthy plan, missing relation, denied read role, unsupported 3D geometry; no MVT SQL, strict activation blocked',flush=True)
    activate={**ext_request,'probe':[z,x,y],'allow_quantized_preview':True}
    assert call(external+'/tegola/activate',activate,'POST')[0]==422
    ext_partial=js(external+'/tegola/activate',{**activate,'operator_partial_preview':True},'POST')
    assert not ext_partial['active'] and ext_partial['preview_active'] and ext_partial['partial'] and ext_partial['issues']==ext_plan['issues'],ext_partial
    assert not js(external+'/tegola/status')['available'],'private preview must never appear as complete public generation'
    assert not (root/'export'/'layer-preflight-external'/'active.json').exists()
    preview_query='?'+urlencode({'binding':ext_partial['preview_binding']})
    preview_url=external+f'/tegola/preview/composite/{z}/{x}/{y}.png'+preview_query
    all_layers={'layers':[{'id':k} for k in external_ids],'renderer':'cpu','recover_sources':True}
    after_prepare=count();assert after_prepare==ext_count+1,'only the healthy query is materialized'
    st,h,raw=call(preview_url,all_layers,'POST')
    assert st==200 and h.get('X-Map-Preview')=='partial' and h.get('X-Map-Partial')=='true',(st,raw[:1000])
    ext_receipt=js(external+'/tegola/preview/diagnostics/'+h['X-Map-Diagnostic']+preview_query)
    assert ext_receipt['requested']==4 and ext_receipt['rendered']==1 and {i['layer_id']:i['reason'] for i in ext_receipt['issues']}==ext_issues,ext_receipt
    st,h,good_raw=call(preview_url,{**all_layers,'layers':[{'id':'healthy'}]},'POST')
    assert st==200 and h.get('X-Map-Preview')=='partial' and h.get('X-Map-Partial')!='true'
    assert Image.open(io.BytesIO(raw)).convert('RGBA').tobytes()==Image.open(io.BytesIO(good_raw)).convert('RGBA').tobytes()
    assert Image.open(io.BytesIO(good_raw)).convert('RGBA').getpixel((128,128))[:3]==(0,255,255)
    assert count()==after_prepare,'omitted layers must never perform SQL'
    assert call(preview_url,{**all_layers,'recover_sources':False},'POST')[0]==400
    assert call(external+f'/tegola/tiles/{z}/{x}/{y}.pbf?map='+ext_partial['map']+'&rev='+ext_rev)[0]!=200
    print('TEGOLA_OPERATOR_PARTIAL_COMPILE_PREVIEW_PASS all healthy pixels exact, three precise layer omissions, no SQL fallback, no production active pointer or PBF',flush=True)
    def layer(id,source,cat,style,lo,hi,visible=True):
     return {'kind':'layer','id':id,'title':id,'source_id':source,'style':style,'min_zoom':lo,'max_zoom':hi,'visible':visible,'filter':{'op':'eq','column':'category','value':cat}}
    mask={'sources':[{'layer_id':'landuse','operation':'include','filter':{'field':'tags.map:quarter_class','op':'in','values':['noncombustible','urban_type']},'min_zoom':10,'max_zoom':22},{'layer_id':'rural','operation':'exclude','filter':{'field':'tags.place','op':'in','values':['village','hamlet']},'min_zoom':10,'max_zoom':22}],'inside_stroke':[1,1,1,1]}
    road={**base_style,'stroke':[1,0,0,1],'width':6,'spatial_mask':mask}
    point={**base_style,'point':[0,0,1,1],'radius':4,'label':{'field':'name','size':14,'placement':'point','min_zoom':14,'max_zoom':22}}
    draft={'title':'Grouped native masks','view':{'lon':lon,'lat':lat,'zoom':z},'sources':[{'kind':'catalog','id':k,'source_id':'regional','table_id':k} for k in ('point','line','polygon')],'nodes':[
     layer('landuse','polygon','urban',base_style,14,22,False),
     layer('rural','polygon','rural',base_style,14,22,False),
     layer('road','line','primary',road,10,22),
     layer('overview','point','overview',{**base_style,'point':[0,1,0,1],'radius':3},1,13),
     layer('places','point','detail',point,14,22)]}
    rev=js(prefix,draft,'PUT')['revision'];plan=js(prefix+'/tegola/prepare',{'revision':rev,'cache_maxzoom':22},'POST')
    assert plan['compile_ready'],plan
    mid=plan['map'];bundle=root/'export'/project/mid
    meta=json.loads((bundle/'export.json').read_text());source=meta['source_manifest']
    assert source['cache_layout']=='group_shards_v1' and source['native_mask_profile']=='zero_buffer_managed_v1'
    leaves=json.loads((bundle/'bindings'/f'{rev}.json').read_text())['leaves'];group=lambda k:leaves[k]['source_layer']
    assert group('places')!=group('overview')
    byname={g['name']:g for g in source['layers']}
    assert 'tags.map:quarter_class' in byname[group('landuse')]['fields'] and 'tags.place' in byname[group('rural')]['fields']
    before=count()
    active=js(prefix+'/tegola/activate',{'revision':rev,'cache_maxzoom':22,'probe':[z,x,y],'allow_quantized_preview':True},'POST');assert active['active'] and count()==before+1
    cache=root/'cache'/mid
    def shard(g,key):
     a,b,c=key;return cache/g/str(a)/str(b)/str(c)
    natural=(z,x,y);coarse=(17,x>>5,y>>5)
    assert not (cache/str(z)/str(x)/str(y)).exists(),'duplicate persistent aggregate cache'
    for k in ('landuse','rural','road','places'):assert shard(group(k),natural).is_file()
    assert not shard(group('overview'),natural).exists(),'inactive group cold materialization'
    assert not shard(group('places'),coarse).exists()
    road_image,road_bytes=png(['road'])
    # Red outside/in exclusion, white within inclusion. Exact original
    # geometry mask sample oracle is a separate native test.
    for px,expected in [(30,(255,0,0)),(90,(255,255,255)),(130,(255,0,0)),(170,(255,255,255)),(230,(255,0,0))]:
     rgb=road_image.getpixel((px,128))[:3];assert all(abs(a-b)<=1 for a,b in zip(rgb,expected)),(px,rgb)
    assert count()==before+1,'hidden mask source should read verified natural shards'
    rich,rich_bytes=png(['places']);assert rich.getchannel('A').getbbox() and count()==before+2
    assert shard(group('places'),coarse).is_file()
    for k in ('landuse','rural','road','overview'):assert not shard(group(k),coarse).exists(),'unrelated group fetched at coarse overlay anchor'
    assert png(['road'])[1]==road_bytes and png(['places'])[1]==rich_bytes and count()==before+2
    # Isolate a failing physical mask shard without querying it or omitting
    # the healthy point group. Corrupt only this disposable test cache proof.
    broken=shard(group('rural'),natural).with_name(f'{y}.rms-proof.json')
    proof=broken.read_bytes();bad_proof=json.loads(proof);bad_proof['sha256']='0'*64
    broken.write_text(json.dumps(bad_proof))
    request={'layers':[{'id':'road'},{'id':'places'}],'renderer':'cpu','buffer':4}
    combined=prefix+f'/composite/{z}/{x}/{y}.png'
    try:
     st,h,raw=call(combined,request,'POST')
     assert st==422 and h.get('X-Map-Partial')!='true',(st,raw[:1000])
     st,h,raw=call(combined,{**request,'recover_sources':True},'POST')
     assert st==200 and h.get('X-Map-Partial')=='true' and h.get('X-Map-Diagnostic'),(st,raw[:1000])
     assert Image.open(io.BytesIO(raw)).convert('RGBA').tobytes()==rich.tobytes(),'partial preview must retain only healthy points, never unmasked roads'
     receipt=js(prefix+'/diagnostics/'+h['X-Map-Diagnostic'])
     assert receipt['requested']==2 and receipt['rendered']==1 and len(receipt['issues'])==1,receipt
     issue=receipt['issues'][0]
     assert issue['layer_id']=='road' and issue['code']=='tegola_source_invalid' and issue['mask_source_id'] in ('rural','landuse'),receipt
     assert count()==before+2,'corrupt sealed group must not cause SQL fallback'
     st,h,raw=call(combined,request,'POST')
     assert st==422 and h.get('X-Map-Partial')!='true','partial response was incorrectly cached as complete'
    finally:broken.write_bytes(proof)
    st,h,raw=call(combined,{**request,'recover_sources':True},'POST')
    assert st==200 and h.get('X-Map-Partial')!='true' and Image.open(io.BytesIO(raw)).convert('RGBA').tobytes()!=rich.tobytes(),(st,raw[:1000])
    assert count()==before+2,'repairing verified proof needs no SQL'
    print('TEGOLA_PARTIAL_GROUP_ACTUAL_PASS corrupt sealed group omitted, healthy pixels exact, dependent mask omitted, strict unchanged, repair restores complete tile, zero SQL',flush=True)
    q='?'+urlencode({'map':mid,'rev':rev})
    # This project includes native-only mask and label paint. Do not expose
    # a misleading MapLibre style or projected private native attributes.
    st,h,raw=call(prefix+f'/tegola/tiles/{z}/{x}/{y}.pbf'+q);assert st==400 and count()==before+2,(st,raw[:500],count())
    lower=(9,x>>(z-9),y>>(z-9));a,b,c=lower
    st,h,raw=call(prefix+f'/composite/{a}/{b}/{c}.png',{'layers':[{'id':'overview'}],'renderer':'cpu','buffer':4},'POST')
    assert st==200 and count()==before+3,(st,raw[:500],count())
    assert shard(group('overview'),lower).is_file()
    for k in ('landuse','rural','road','places'):assert not shard(group(k),lower).exists()
    stop(p);p=boot(log)
    assert png(['road'])[1]==road_bytes and png(['places'])[1]==rich_bytes and count()==before+3
    assert call(prefix+f'/composite/{a}/{b}/{c}.png',{'layers':[{'id':'overview'}],'renderer':'cpu','buffer':4},'POST')[2]==raw and count()==before+3
    # Independent compatible browser project preserves both latent and visible
    # point groups, with no native-only paint. One source group is requested
    # per physical XYZ and the same proof is reused after restart.
    basic='/api/projects/group-layout-browser'
    js(basic,{'title':'Grouped standard vectors','clone_configured':False},'POST')
    point_basic={**base_style,'point':[0,0,1,1],'radius':4}
    d={'title':'Grouped standard vectors','sources':[{'kind':'catalog','id':'point','source_id':'regional','table_id':'point'}],'nodes':[
     layer('overview','point','overview',{**base_style,'point':[0,1,0,1],'radius':3},1,13),
     layer('places','point','detail',point_basic,14,22)]}
    br=js(basic,d,'PUT')['revision'];bp=js(basic+'/tegola/prepare',{'revision':br,'cache_maxzoom':22},'POST')
    assert bp['compile_ready'] and bp['maplibre_style_compatible'],bp
    bm=bp['map'];broot=root/'export'/'group-layout-browser'/bm
    bleaves=json.loads((broot/'bindings'/f'{br}.json').read_text())['leaves']
    bg=lambda k:bleaves[k]['source_layer']
    # Simple same-source point leaves are deliberately coalesced: exact
    # per-member source visibility, not redundant physical groups, controls
    # the materialization. Check both raw membership token bytes and residency.
    assert bg('places')==bg('overview'),bleaves
    member={k:('|'+bleaves[k]['member']+'|').encode() for k in ('places','overview')}
    assert member['places']!=member['overview']
    bcache=root/'cache'/bm
    baseline=count()
    js(basic+'/tegola/activate',{'revision':br,'cache_maxzoom':22,'probe':[z,x,y],'allow_quantized_preview':True},'POST')
    assert count()==baseline+1
    q='?'+urlencode({'map':bm,'rev':br})
    st,h,raw=call(basic+f'/tegola/tiles/{z}/{x}/{y}.pbf'+q);assert st==200 and count()==baseline+1,(st,raw[:500],count())
    assert h.get('Content-Encoding')=='gzip' and gzip.decompress(raw)
    assert member['places'] in gzip.decompress(raw) and member['overview'] not in gzip.decompress(raw)
    assert (bcache/bg('places')/str(z)/str(x)/str(y)).is_file()
    st,h,raw=call(basic+f'/tegola/tiles/{a}/{b}/{c}.pbf'+q);assert st==200 and count()==baseline+2,(st,raw[:500],count())
    assert member['overview'] in gzip.decompress(raw) and member['places'] not in gzip.decompress(raw)
    assert (bcache/bg('overview')/str(a)/str(b)/str(c)).is_file()
    assert not (bcache/str(z)/str(x)/str(y)).exists()
    stop(p);p=boot(log)
    assert call(basic+f'/tegola/tiles/{a}/{b}/{c}.pbf'+q)[2]==raw and count()==baseline+2
    print('TEGOLA_GROUP_LAYOUT_NATIVE_MASK_PASS actual grouped native masks and fine/coarse overlay; hidden dependencies, one SQL per missing group batch, native-only paint rejected from PBF, separate compatible lower overview PBF, warm/restart SQL0, no aggregate disk')
    # The complete two-layer tile was just verified and may now be cached;
    # remove only the temporary fixture's entire PNG cache via its scoped API
    # before the real browser observes the fault (not the vector cache).
    if OUT is not None:
     OUT.mkdir(parents=True,exist_ok=True)
     # Rebuild the same tile at a different renderer cache lineage using
     # an explicit disk clear action, then verify the operator warning.
     js(prefix+'/cache/clear',{},'POST')
     broken.write_text(json.dumps(bad_proof))
     try:
      with sync_playwright() as pw:
       browser=pw.chromium.launch(executable_path=shutil.which('google-chrome') or shutil.which('chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader'])
       for width,height in ((1280,900),(390,844)):
        page=browser.new_page(viewport={'width':width,'height':height})
        page.goto(base+'/studio?project='+project+'&lang=ru')
        page.locator('#health[data-status=ok]').wait_for(state='attached')
        panel=page.get_by_role('alert',name='Ошибки отрисовки')
        panel.wait_for(timeout=120000)
        assert panel.get_by_text('Карта отрисована частично').is_visible()
        panel.get_by_text('Где ошибки',exact=True).click()
        assert panel.get_by_text('Tegola отклонил геометрию, атрибуты или целостность кэша группы.',exact=False).count()>0
        assert panel.get_by_text('Маска недоступна:',exact=False).count()>0
        page.screenshot(path=str(OUT/f'tegola-partial-layer-{width}.png'))
        page.close()
       # Normal one-click preparation of a saved project that cannot fully
       # compile automatically displays the private healthy-layer preview.
       # No special operator API step or separate project is needed.
       for width,height in ((1280,900),(390,844)):
        page=browser.new_page(viewport={'width':width,'height':height});urls=[]
        page.on('request',lambda r:urls.append(r.url));page.goto(base+'/studio?project=layer-preflight-external&lang=ru')
        page.locator('#health[data-status=ok]').wait_for(state='attached')
        page.locator('.tegola-map-preparation').get_by_role('button',name='Подготовить кеш Tegola').click()
        banner=page.get_by_role('status',name='Частичный просмотр Tegola')
        banner.wait_for(timeout=120000)
        assert page.get_by_role('button',name='PBF + JSON',exact=True).is_disabled()
        banner.get_by_text('Ошибки подготовки',exact=False).click()
        assert banner.get_by_text('catalog_permission_denied',exact=False).count()>0
        page.wait_for_function("document.querySelector('[aria-label=\"Ошибки отрисовки\"]')!==null",timeout=120000)
        assert any('/tegola/preview/composite/' in u for u in urls),urls
        assert not any('/tegola/tiles/' in u for u in urls)
        page.screenshot(path=str(OUT/f'tegola-compile-partial-{width}.png'));page.close()
       browser.close()
     finally:broken.write_bytes(proof)
     print('TEGOLA_PARTIAL_BROWSER_PASS actual desktop and mobile diagnostics with dependent layer omitted and private compiled-subset auto preview',flush=True)
    # A new saved revision invalidates the previously addressed private
    # binding, even though its vector bytes remain immutable on disk.
    ext_draft['title']='External source preflight changed'
    changed=js(external,ext_draft,'PUT')['revision']
    assert changed!=ext_rev
    assert call(preview_url,all_layers,'POST')[0]==409,'stale preview revision remained available'
    assert not (root/'export'/'layer-preflight-external'/'active.json').exists()
    print('TEGOLA_OPERATOR_PARTIAL_REVISION_FENCE_PASS stale binding rejected, production untouched',flush=True)
   finally:
    if p.poll() is None:stop(p)
    if sys.exc_info()[0]:print((root/'server.log').read_text()[-16000:],file=sys.stderr)
finally:
 sql(f'DROP SCHEMA {schema} CASCADE; DROP SCHEMA {external_schema} CASCADE')
