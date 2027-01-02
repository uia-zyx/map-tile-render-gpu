"""Dense actual PostGIS polygon overview: bounded subpixel generalization,
unchanged native filters/feature footprint, exact adjacent tile seam oracle.
Disposable CI DB only; CPU proof (not a physical CUDA benchmark)."""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.error,urllib.parse,urllib.request
from PIL import Image,ImageChops
binary=pathlib.Path(sys.argv[1]).resolve();container=sys.argv[2]
schema='map_overview_budget_fixture';O=20037508.342789244;z=7;x=76;y=40;span=2*O/(1<<z);seam=-O+(x+1)*span;top=O-y*span
def sql(query):
 return subprocess.check_output(['docker','exec',container,'psql','-XAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','map_test','-c',query]).decode().strip()
def rgba(data):return Image.open(io.BytesIO(data)).convert('RGBA')
# 648 valid non-overlapping 4km forest patches, each with a dense 120m
# sawtooth boundary, crossing the actual z7 seam. This is subpixel detail:
# 60m keeps about 500 vertices/feature, 0.35px retains the same large surface.
# One interior hole is preserved independently of the boundary simplification.
sql(f"""
CREATE SCHEMA {schema};
CREATE TABLE {schema}.planet_osm_polygon (id text PRIMARY KEY, category text, way geometry(Polygon,3857));
WITH edges AS (SELECT e,i,4000.0*i/128.0 a,120.0*(i%2) d FROM generate_series(0,3)e CROSS JOIN generate_series(0,127)i),
ring AS (SELECT ST_MakeLine(ST_SetSRID(ST_MakePoint(
CASE e WHEN 0 THEN a WHEN 1 THEN 4000+d WHEN 2 THEN 4000-a ELSE -d END,
CASE e WHEN 0 THEN -d WHEN 1 THEN a WHEN 2 THEN 4000+d ELSE 4000-a END),3857) ORDER BY e,i) l FROM edges),
poly AS (SELECT ST_MakePolygon(ST_AddPoint(l,ST_StartPoint(l))) g FROM ring),
grid AS (SELECT gx,gy,ST_Translate(g,{seam}-104000+6000*gx,{top}-130000+6000*gy) g FROM poly CROSS JOIN generate_series(0,35)gx CROSS JOIN generate_series(0,17)gy)
INSERT INTO {schema}.planet_osm_polygon SELECT gx||'-'||gy,'forest', CASE WHEN gx=17 AND gy=8 THEN ST_Difference(g,ST_MakeEnvelope({seam}-700,{top}-130000+6000*gy+900,{seam}+700,{top}-130000+6000*gy+2800,3857)) ELSE g END FROM grid;
INSERT INTO {schema}.planet_osm_polygon VALUES ('not-forest','water', ST_MakeEnvelope({seam}-5000,{top}-200000,{seam}+5000,{top}-190000,3857));
CREATE INDEX ON {schema}.planet_osm_polygon USING gist(way);
ANALYZE {schema}.planet_osm_polygon;
GRANT USAGE ON SCHEMA {schema} TO map_reader;
GRANT SELECT ON {schema}.planet_osm_polygon TO map_reader;
""")
try:
 tolerance=.35*span/256
 orig,old,new,area,valid,holes=sql(f"""SELECT count(*),sum(ST_NPoints(ST_SimplifyPreserveTopology(way,60))),sum(ST_NPoints(ST_SimplifyPreserveTopology(way,{tolerance}))),sum(ST_Area(ST_SimplifyPreserveTopology(way,{tolerance})))/sum(ST_Area(way)),bool_and(ST_IsValid(ST_SimplifyPreserveTopology(way,{tolerance}))),sum(ST_NumInteriorRings(ST_SimplifyPreserveTopology(way,{tolerance}))) FROM {schema}.planet_osm_polygon WHERE category='forest'""").split('|')
 assert int(orig)==648 and int(old)>250000 and int(new)<5000 and .95<float(area)<1.05 and valid=='t' and holes=='1',(orig,old,new,area,valid,holes)
 print('OVERVIEW_NATIVE_GEOMETRY',orig,old,new,'area_ratio',area,'hole',holes,flush=True)
 with tempfile.TemporaryDirectory() as work:
  root=pathlib.Path(work)
  style={'fill':[.65,.77,.55,.72],'stroke':[.42,.54,.32,.48],'width':.65,'generalize':True,'generalization':{'max_zoom':15,'line_tolerance_px':0,'min_polygon_bbox_px2':2,'min_line_extent_px':0,'point_cell_px':0,'polygon_tolerance_px':0,'aggregate_buildings':False}}
  layer={'id':'overview-forest','title':'Dense forest overview','kind':'postgis','style':style,'min_zoom':5,'max_zoom':11,'postgis_simplify_m':60}
  cfg={'renderer':'cpu','layers':[layer],'catalog':{'sources':[{'id':'regional','title':'Dense OSM polygon fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':'areas','schema':schema,'table':'planet_osm_polygon','geometry_column':'way'}]}],'trees':[{'source_id':'regional','table_id':'areas','nodes':[{'kind':'layer','layer_id':'overview-forest','filter':{'op':'eq','column':'category','value':'forest'}}]}]}}
  # Separate saved full-detail style provides an independent entrypoint
  # against which the explicit preview can be checked.
  full={**style,'generalize':False}
  cfg['layers'].append({**layer,'id':'forest-full','style':full})
  cfg['catalog']['trees'][0]['nodes'].append({'kind':'layer','layer_id':'forest-full','filter':{'op':'eq','column':'category','value':'forest'}})
  (root/'config.json').write_text(json.dumps(cfg))
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
  env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_SOURCE_REVISION='overview-budget-fixture',MAP_POSTGIS_TIGHT_POLYGON_BOUNDS='1',MAP_POSTGIS_LARGE_RENDER='1',MAP_DISK_TILE_CACHE_MODE='off',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
  env.pop('RUST_LOG',None)
  def request(path,body=None):
   q=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),headers={'Content-Type':'application/json'})
   try:
    with urllib.request.urlopen(q,timeout=90) as r:return r.status,int(r.headers.get('X-Map-Request-Id','0')),r.read()
   except urllib.error.HTTPError as e:return e.code,int(e.headers.get('X-Map-Request-Id','0')),e.read()
  def ok(path,body=None):
   status,rid,data=request(path,body);assert status==200,(path,status,data[:500]);return rid,data
  def telemetry(rid):
   with (root/'server.log').open() as f:return [json.loads(l)['fields'] for l in f if l.startswith('{') and 'map_observability' in l and json.loads(l)['fields'].get('request_id')==rid]
  query=urllib.parse.urlencode(dict(layers='overview-forest',priorities='0',buffer=0,renderer='cpu'))
  with (root/'server.log').open('w') as log:
   p=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
   try:
    for _ in range(250):
     try:
      if request('/healthz')[0]==200:break
     except OSError:pass
     assert p.poll() is None
     time.sleep(.15)
    else:raise AssertionError('renderer readiness')
    # Explicit non-generalized style retains configured 60m source
    # geometry. The former aggregate mesh budget is no longer a CPU cap:
    # require the complete original input, a real ordered raster above 8M
    # vertices, and identical preview and saved rendering.
    path=f'/composite/{z}/{x}/{y}.png'
    before=(root/'server.log').stat().st_size
    rid,full_data=ok(path,{'layers':[{'id':'overview-forest','style':full}],'renderer':'cpu','recover_sources':True})
    full_img=rgba(full_data)
    assert full_img.size==(256,256) and full_img.getchannel('A').getbbox() and full_img.getchannel('A').histogram()[0]>0
    ev=telemetry(rid)
    assert not any(f.get('message')=='overview_screen_simplification' for f in ev),ev
    assert any(f.get('message')=='postgis_transport' and f.get('features')==int(orig) and f.get('vertices')==int(old) for f in ev),ev
    with (root/'server.log').open('rb') as f:
     f.seek(before);records=[json.loads(line)['fields'] for line in f if line.startswith(b'{')]
    assert any(f.get('message')=='ordered_cpu_polygon_raster' and f.get('vertices',0)>8_000_000 for f in records),records
    full_query=urllib.parse.urlencode(dict(layers='forest-full',priorities='0',buffer=0,renderer='cpu'))
    _,saved=ok(f'/composite/{z}/{x}/{y}.png?'+full_query)
    assert rgba(saved).tobytes()==full_img.tobytes()
    # The independent ordinary single-layer route must not use a partial
    # result or change feature order/alpha either.
    _,single=ok(f'/tiles/forest-full/{z}/{x}/{y}.png?renderer=cpu')
    assert rgba(single).tobytes()==full_img.tobytes()
    print('OVERVIEW_FULL_DETAIL_PASS',orig,old,'source vertices; ordered mesh >8M; exact preview/saved/single pixels',flush=True)
    imgs=[]
    for xx in (x,x+1):
     start=time.perf_counter();rid,data=ok(f'/composite/{z}/{xx}/{y}.png?'+query);img=rgba(data)
     assert img.size==(256,256) and img.getchannel('A').getbbox() and img.getchannel('A').histogram()[0]>0
     ev=telemetry(rid);assert any(f.get('message')=='overview_screen_simplification' and abs(f.get('tolerance_m',0)-tolerance)<.001 for f in ev),ev
     # Ordinary unfrozen external PostGIS deliberately has no generated-vector cache.
     assert any(f.get('stage')=='postgis_source' and f.get('outcome')=='direct_uncached' for f in ev),ev
     assert any(f.get('stage')=='postgis_query' and f.get('outcome')=='ok' for f in ev),ev
     assert any(f.get('message')=='postgis_transport' and f.get('features',0)>0 and 0<f.get('vertices',0)<5000 for f in ev),ev
     imgs.append(img);print('OVERVIEW_Z7_RENDER',xx,round((time.perf_counter()-start)*1000,1),'ms',len(data),'bytes',flush=True)
    rid,data=ok(f'/metatiles/{z}/{x}/{y}.png?'+query+'&span=2');meta=rgba(data);assert meta.size==(512,512)
    # Same source tolerance for ordinary and expanded tiles, no tile-local
    # geometry clipping/simplifying before projection. Compare actual edge
    # colors/alpha to the single expanded render along the crossing forest.
    for i,img in enumerate(imgs):
     crop=meta.crop((256*i,0,256*(i+1),256))
     seam_box=(254,0,256,256) if i==0 else (0,0,2,256)
     diff=ImageChops.difference(img.crop(seam_box),crop.crop(seam_box))
     assert max(v[1] for v in diff.getextrema())<=1,(i,diff.getextrema())
    assert any(imgs[0].getpixel((255,yy))[3]>0 and imgs[1].getpixel((0,yy))[3]>0 for yy in range(256)),'fixture must visibly cross seam'
    # Native typed filter must still omit the large nonforest polygon.
    px=round(256*(seam-2500-(-O+x*span))/span);py=round(256*(top-(top-195000))/span)
    assert imgs[0].getpixel((px,py))[3]==0 and full_img.getpixel((px,py))[3]==0,'filtered water leaked'
    # At z10 stock 60m wins: no adaptive tolerance log, no changed rule.
    xx=(x+1)<<3;yy=y<<3;rid,data=ok(f'/composite/10/{xx}/{yy}.png?'+query);assert rgba(data).size==(256,256)
    assert not any(f.get('message')=='overview_screen_simplification' for f in telemetry(rid))
    print('OVERVIEW_SCREEN_SIMPLIFICATION_PASS: real dense z7 full geometry rendered; complete filtered CPU PNGs; z7 adjacent/expanded seam; original z10 tolerance retained',flush=True)
   finally:
    if p.poll() is None:p.terminate();p.wait(10)
    if sys.exc_info()[0]:print((root/'server.log').read_text()[-24000:],file=sys.stderr)
finally:sql(f'DROP SCHEMA {schema} CASCADE')
