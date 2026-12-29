"""Actual managed lower-band demand, no child or duplicate idle SQL.
Uses only the disposable integration PostGIS database; real PNG oracle."""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();container=sys.argv[2]
generation='29ab12cd34ef5678';schema='map_region_'+generation
def sql(query):return subprocess.check_output((['docker','exec',container] if container!='local' else [])+['psql','-XAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','map_test','-c',query]).decode().strip()
def stats():
 return int(sql("SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query LIKE '%"+schema+"%' AND query NOT LIKE '%pg_stat_statements%'"))
def xy(z):
 return int((37.6031+180)/360*(1<<z)),int((1-math.asinh(math.tan(math.radians(54.2031)))/math.pi)/2*(1<<z))
def alpha(png):return Image.open(io.BytesIO(png)).convert('RGBA').getchannel('A').getbbox()
sql(f"CREATE SCHEMA {schema}; CREATE TABLE {schema}.planet_osm_point AS SELECT id,name,tags,geom AS way FROM map_tile_test.parent_base; INSERT INTO {schema}.planet_osm_point VALUES ('far','Independent filter', '{{\"class\":\"alternate\"}}'::jsonb, ST_Transform(ST_SetSRID(ST_MakePoint(37.61,54.2031),4326),3857)); ALTER TABLE {schema}.planet_osm_point ADD PRIMARY KEY(id); CREATE INDEX ON {schema}.planet_osm_point USING gist(way); ANALYZE {schema}.planet_osm_point; GRANT USAGE ON SCHEMA {schema} TO map_reader; GRANT SELECT ON {schema}.planet_osm_point TO map_reader")
try:
 with tempfile.TemporaryDirectory() as work:
  root=pathlib.Path(work);pointer=root/'active-generation';pointer.write_text(generation)
  style={'point':[1,0,0,1],'radius':7,'generalize':False}
  cfg={'renderer':'cpu','layers':[{'id':'ordinary','title':'Ordinary fixture','kind':'postgis','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','table':'map_tile_test.parent_base','geometry_column':'geom','style':style}],'catalog':{'sources':[{'id':'regional','title':'Managed fixture','dsn_env':'MAP_REGION_DSN','tables':[{'id':'points','schema':schema,'table':'planet_osm_point','geometry_column':'way'}]}]}}
  (root/'config.json').write_text(json.dumps(cfg))
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
  env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_REGION_DSN=env['MAP_TILE_TEST_POSTGIS_DSN'],MAP_POSTGIS_FINAL_STATIC_GENERATION=generation,MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_POSTGIS_PARENT_ZOOM='1,4,8,12,14,18',MAP_POSTGIS_PARENT_MAX_ZOOM='22',MAP_POSTGIS_PARENT_TTL_SECS='300',MAP_POSTGIS_PARENT_DISK_DIR=str(root/'parent-cache'),MAP_POSTGIS_PARENT_DISK_MAX_MIB='unlimited',MAP_POSTGIS_EXACT_DISK_RESERVE_MIB='256',MAP_POSTGIS_PARENT_INTERACTIVE_POLICY='regional-auto',MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0',MAP_POSTGIS_QUERY_CACHE_EPOCH='lower-demand-fixture',MAP_POSTGIS_EXACT_DISK='0',MAP_DISK_TILE_CACHE_MODE='off',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json',MAP_POSTGIS_PARENT_TRACE='1')
  env.pop('RUST_LOG',None)
  def request(path,body=None,method=None):
   q=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'})
   try:
    with urllib.request.urlopen(q,timeout=65) as r:return r.status,int(r.headers.get('X-Map-Request-Id','0')),r.read()
   except urllib.error.HTTPError as e:return e.code,0,e.read()
  def get(path,body=None,method=None):
   status,rid,data=request(path,body,method);assert status==200,(path,status,data[:500]);return rid,data
  def obj(path,body=None,method=None):return json.loads(get(path,body,method)[1])
  def project(name):return '/api/projects/'+name
  def draft(value):
   return {'title':'Lower demand fixture','sources':[{'kind':'catalog','id':'source','source_id':'regional','table_id':'points'}],'nodes':[{'kind':'layer','id':'p','title':'Point','source_id':'source','filter':{'op':'eq','column':'id','value':value},'min_zoom':1,'max_zoom':22,'style':style}]}
  def create(name,value='b'):obj(project(name),{'title':'Demand fixture','clone_configured':False},'POST');obj(project(name),draft(value),'PUT')
  def health(name):return obj(project(name)+'/healthz')['postgis_query_cache']['parent']
  def render(name,z,x=None,y=None):
   a,b=xy(z);x=a if x is None else x;y=b if y is None else y
   return get(project(name)+f'/composite/{z}/{x}/{y}.png?layers=p&renderer=cpu')
  def events():
   with (root/'server.log').open() as f:return [json.loads(l)['fields'] for l in f if l.startswith('{') and 'map_observability' in l]
  def cold_assert(name,z,parent):
   before=stats();prev=health(name);rid,png=render(name,z);assert alpha(png)
   # The background worker may already be running when health returns.
   # The request trace counts foreground SQL independently.
   e=[f for f in events() if f.get('request_id')==rid]
   assert sum(f.get('stage')=='postgis_query' and f.get('outcome')=='ok' for f in e)==1,e
   assert any(f.get('message')=='parent_demand_served' and f.get('parent_zoom')==parent for f in e),e
   assert any(f.get('stage')=='postgis_source' and f.get('outcome')=='parent_cache_hit' for f in e),e
   time.sleep(2.0)
   # One foreground SQL plus each coarser configured managed anchor.
   extra={8:2,12:3}[parent]
   assert health(name)['complete_blocks']==prev['complete_blocks']+1+extra
   assert stats()==before+1+extra and health(name)['background_started']==prev['background_started']+extra,('redundant idle SQL',name,z,before,stats(),health(name))
   return png
  with (root/'server.log').open('a') as log:
   def boot():
    p=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
    for _ in range(250):
     try:
      if request('/healthz')[0]==200:return p
     except OSError:pass
     if p.poll() is not None:break
     time.sleep(.15)
    if p.poll() is None:p.terminate();p.wait(10)
    raise AssertionError('renderer readiness')
   def stop(p):
    p.terminate();p.wait(10)
   p=boot()
   try:
    create('warm-demand');create('cold-demand')
    h=health('warm-demand');assert h['strict_managed_only'] and h['interactive_policy']=='strict' and h['strict_anchor']==14,h
    snapshots=[('warm-demand',8,*xy(8),cold_assert('warm-demand',8,8))]
    before=stats()
    for z in (10,12,13):
     rid,png=render('warm-demand',z);assert alpha(png)
     e=[f for f in events() if f.get('request_id')==rid]
     assert any(f.get('stage')=='postgis_source' and f.get('outcome')=='parent_cache_hit' for f in e),e
     assert not any(f.get('stage')=='postgis_query' for f in e),e
     snapshots.append(('warm-demand',z,*xy(z),png))
    time.sleep(2.0);assert stats()==before,('older eligible ancestor',stats(),before)
    png=cold_assert('cold-demand',13,12);x,y=xy(13);snapshots.append(('cold-demand',13,x,y,png))
    before=stats();rid,sibling=render('cold-demand',13,x^1,y);assert stats()==before
    snapshots.append(('cold-demand',13,x^1,y,sibling));time.sleep(2.0);assert stats()==before
    # High detail must still be a strict z14 source, never fall back to z8
    # or the lower managed path even when those volumes already cover it.
    before=stats();prior=health('warm-demand');rid,high=render('warm-demand',15);assert alpha(high)
    e=[f for f in events() if f.get('request_id')==rid]
    assert stats()==before+1 and health('warm-demand')['strict_served']==prior['strict_served']+1,e
    assert any(f.get('message')=='strict_parent_lookup' and f.get('parent_zoom')==14 for f in e),e
    assert not any(f.get('message')=='parent_demand_served' for f in e),e
    snapshots.append(('warm-demand',15,*xy(15),high))
    # Strict cold must stream one complete parent, including an authoritative
    # empty result. A ready manifest (even zero pages) survives process restart.
    create('empty-demand','missing-native-id')
    # Populate unrelated configured overview ancestors before measuring the
    # strict z14 cold query. Lower-band idle warmup is an independent policy.
    _,empty_lower=render('empty-demand',13);assert not alpha(empty_lower)
    time.sleep(2.0)
    before=stats();rid,empty=render('empty-demand',18)
    assert not alpha(empty) and stats()==before+1,('empty parent one SQL',stats(),before)
    e=[f for f in events() if f.get('request_id')==rid]
    assert any(f.get('message')=='strict_parent_paged_selected' and f.get('pages')==0 and f.get('selected_rows')==0 for f in e),e
    x,y=xy(18);dx=1 if x%16<15 else -1
    assert (x+dx)//16==x//16
    snapshots.append(('empty-demand',18,x,y,empty))
    before=stats();rid,empty_neighbor=render('empty-demand',18,x+dx,y)
    assert not alpha(empty_neighbor) and stats()==before,('empty sibling SQL',stats(),before)
    snapshots.append(('empty-demand',18,x+dx,y,empty_neighbor))
    # The previously cold z15 source must also select native rows at z18 and
    # a sibling from the same z14 manifest, without child/exact queries.
    for qx in (x,x+dx):
     before=stats();rid,neighbor=render('warm-demand',18,qx,y)
     assert stats()==before,('warm z18 parent SQL',stats(),before)
     snapshots.append(('warm-demand',18,qx,y,neighbor))
    before=stats();time.sleep(2.0);assert stats()==before,('duplicate strict manifest idle SQL',before,stats())
    stop(p);p=boot();before=stats()
    for name,z,x,y,png in snapshots:assert render(name,z,x,y)[1]==png,(name,z,'cold disk PNG')
    time.sleep(2.0);assert stats()==before and health('warm-demand')['loads_started']==0 and health('cold-demand')['loads_started']==0
    # Independent parent-off oracle, never rely on warm rendered output.
    stop(p);env.update(MAP_POSTGIS_PARENT_ZOOM='off',MAP_POSTGIS_PARENT_INTERACTIVE_POLICY='eager');p=boot()
    before=stats()
    for name,z,x,y,png in snapshots:assert render(name,z,x,y)[1]==png,(name,z,'exact SQL PNG')
    assert stats()==before+len(snapshots),(before,stats(),len(snapshots))
    stop(p);env.update(MAP_POSTGIS_PARENT_ZOOM='1,4,8,12,14,18',MAP_POSTGIS_PARENT_INTERACTIVE_POLICY='regional-auto');p=boot()
    obj(project('cold-demand'),draft('far'),'PUT')
    before=stats();rid,filtered=render('cold-demand',13);assert filtered!=snapshots[4][4]
    time.sleep(2.0);assert stats()==before+4
    stop(p);env.update(MAP_POSTGIS_PARENT_ZOOM='off',MAP_POSTGIS_PARENT_INTERACTIVE_POLICY='eager');p=boot()
    assert render('cold-demand',13)[1]==filtered
    stop(p);env.update(MAP_POSTGIS_PARENT_ZOOM='1,4,8,12,14,18',MAP_POSTGIS_PARENT_INTERACTIVE_POLICY='regional-auto');p=boot()
    # Invalidate the managed-generation attestation before changing old rows:
    # below strict zoom the exact mutable fallback must not serve stale raw
    # data; strict detail must fail closed instead of child SQL.
    pointer.write_text('ffffffffffffffff')
    sql(f"UPDATE {schema}.planet_osm_point SET way=ST_Translate(way,100000,100000) WHERE id='b'")
    event_start=len(events());before=stats();rid,changed=render('warm-demand',13);assert changed!=snapshots[3][4] and stats()==before+1
    x,y=xy(15);status,_,_=request(project('warm-demand')+f'/composite/15/{x}/{y}.png?layers=p&renderer=cpu');assert status in (422,503)
    # The low exact fallback must not enqueue speculative ordinary keys
    # for the revoked managed generation. Wait through the idle grace,
    # then assert both database and request-level zero extra data SQL.
    time.sleep(2.0)
    assert stats()==before+1,(before,stats(),events()[event_start:])
    assert not any(e.get('request_id')==0 and e.get('stage')=='postgis_query' for e in events()[event_start:]),events()[event_start:]
    print('LOWER PARENT DEMAND PASS: managed z8→10/12/13 ready coverage, cold z13→z12 one parent SQL, sibling/restart zero SQL, idle duplicate avoided, strict high z14 preserved, direct PNG exact, filter and generation fenced')
   finally:
    if p.poll() is None:stop(p)
    if sys.exc_info()[0]:print((root/'server.log').read_text()[-24000:],file=sys.stderr)
finally:
 sql(f'DROP SCHEMA {schema} CASCADE')
