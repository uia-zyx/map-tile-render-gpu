"""Native startup fixture: real managed PostGIS, no project API writes or manual activation.
Usage: ... <native server> <Go helper> <disposable Docker PG container|local>.
The real regional PBF importer runs the same endpoint assertions in examples/tests.
"""
import contextlib,io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(sys.argv[1]).resolve();HELPER=pathlib.Path(sys.argv[2]).resolve();CONTAINER=sys.argv[3]
GEN='a128d051a4b607dc';SCHEMA='map_region_'+GEN

def sql(q):
 return subprocess.check_output((['docker','exec',CONTAINER] if CONTAINER!='local' else [])+['psql','-XAt','-v','ON_ERROR_STOP=1','-U',os.environ.get('TEGOLA_TEST_ADMIN','postgres'),'-d','map_test','-c',q],text=True).strip()
def count():
 return json.loads(sql("""SELECT json_build_object('mvt',coalesce(sum(calls) FILTER (WHERE query ILIKE '%ST_AsMVT(%'),0),'direct',coalesce(sum(calls) FILTER (WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED'),0)) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query LIKE '%"""+SCHEMA+"%'") )
def xy(view):
 z=view['zoom'];n=2**z
 return z,int((view['lon']+180)/360*n),int((1-math.asinh(math.tan(math.radians(view['lat'])))/math.pi)/2*n)

def req(base,path):
 try:
  with urllib.request.urlopen(base+path,timeout=90) as r:return r.headers,r.read()
 except urllib.error.HTTPError as e:raise AssertionError((path,e.code,e.read()[:500])) from e

def obj(base,path):return json.loads(req(base,path)[1])

def verified(base,root):
 listing=obj(base,'/api/projects');key=listing['default_project']
 if key!='example-tegola-base':
  # Diagnostic only, never turns a manually activated project into a test pass.
  prefix='/api/projects/example-tegola-base'
  if any(p['id']=='example-tegola-base' for p in listing['projects']):
   saved=obj(base,prefix);revision=saved['revision'];draft=saved['active'];z,x,y=xy(draft['view'])
   def post(path,body):
    r=urllib.request.Request(base+prefix+path,data=json.dumps(body).encode(),headers={'Content-Type':'application/json'},method='POST')
    try:
     with urllib.request.urlopen(r,timeout=90) as out:return out.status,json.loads(out.read())
    except urllib.error.HTTPError as e:return e.code,json.loads(e.read())
   st,plan=post('/tegola/plan',{'revision':revision,'cache_maxzoom':22});print('TEGOLA_FRESH_PLAN_FAILURE',st,json.dumps(plan),flush=True)
   print('TEGOLA_FRESH_STATUS_FAILURE',json.dumps(obj(base,prefix+'/tegola/status')),flush=True)
   if plan.get('compile_ready'):
    st,out=post('/tegola/activate',{'revision':revision,'cache_maxzoom':22,'probe':[z,x,y],'allow_quantized_preview':True,'offline_only':False});print('TEGOLA_FRESH_ACTIVATION_DIAGNOSTIC',st,json.dumps(out),flush=True)
    if st==200 and out.get('active'):
     ids=','.join(n['id'] for n in draft['nodes']);url=prefix+f'/composite/{z}/{x}/{y}.png?'+urllib.parse.urlencode({'layers':ids,'renderer':'cpu'})
     try:
      with urllib.request.urlopen(base+url,timeout=90) as r:print('TEGOLA_FRESH_PNG_DIAGNOSTIC',r.status,len(r.read()),flush=True)
     except urllib.error.HTTPError as e:print('TEGOLA_FRESH_PNG_DIAGNOSTIC',e.code,e.read()[:1000].decode('utf-8','replace'),flush=True)

 assert key=='example-tegola-base',listing
 assert key in {p['id'] for p in listing['projects']}
 prefix='/api/projects/'+key;saved=obj(base,prefix);revision=saved['revision'];draft=saved['active'];assert len(draft['nodes'])==24 and len(draft['sources'])==24
 status=obj(base,prefix+'/tegola/status');assert status['available'] and status['style_revision']==revision and status['data_revision']==GEN and status['maxzoom']==22 and status['maplibre_unsupported'] is False,status
 z,x,y=xy(draft['view']);ids=','.join(n['id'] for n in draft['nodes']);q=urllib.parse.urlencode({'layers':ids,'renderer':'cpu'})
 url=prefix+f'/composite/{z}/{x}/{y}.png?'+q
 pbf=prefix+f'/tegola/tiles/{z}/{x}/{y}.pbf?'+urllib.parse.urlencode({'map':status['map'],'rev':revision})
 before=count();hp,raw=req(base,pbf);h,png=req(base,url);after=count()
 assert raw and hp.get_content_type()=='application/vnd.mapbox-vector-tile' and h.get_content_type()=='image/png'
 assert Image.open(io.BytesIO(png)).convert('RGBA').getchannel('A').getbbox()
 assert req(base,pbf)[1]==raw and req(base,url)[1]==png and count()==after and before==after and after['direct']==0,(before,after,count())
 return revision,raw,png,(root/'projects'/key/'active.json').read_bytes(),after

def browser_verified(base):
 import shutil
 from playwright.sync_api import sync_playwright
 out=pathlib.Path(os.environ['RMS_FRESH_BROWSER_OUT']) if os.environ.get('RMS_FRESH_BROWSER_OUT') else None
 if out is not None:out.mkdir(parents=True,exist_ok=True)
 with sync_playwright() as pw:
  browser=pw.chromium.launch(executable_path=shutil.which('google-chrome') or shutil.which('chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader'])
  for w,h in ((1280,900),(390,844)):
   page=browser.new_page(viewport={'width':w,'height':h});requests=[];responses=[];errors=[]
   page.on('request',lambda r:requests.append(r.url));page.on('response',lambda r:responses.append((r.url,r.status)));page.on('pageerror',lambda e:errors.append(str(e)))
   page.goto(base+'/studio?lang=ru');page.wait_for_url('**/*project=example-tegola-base*',timeout=20000)
   page.locator('#health[data-status=ok]').wait_for(state='attached')
   page.wait_for_function("document.querySelector('#tileStatus')?.innerText.match(/^PNG · [1-9]/)",timeout=120000)
   assert any('/api/projects/example-tegola-base/composite/' in u and code==200 for u,code in responses),responses[-15:]
   if out is not None:page.locator('#map').screenshot(path=str(out/f'fresh-default-png-{w}.png'))
   before=len(requests);page.get_by_role('button',name='PBF + JSON',exact=True).click()
   page.wait_for_function("document.querySelector('[data-vector-state=ready],[data-vector-state=error]')!==null",timeout=120000)
   assert page.locator('[data-vector-state=ready]').count()==1,(responses[-20:],page.locator('.maplibre-state').inner_text())
   urls=requests[before:];assert any('/tegola/style.json?' in u for u in urls) and any('/tegola/tiles/' in u for u in urls) and not any('/mvt-composite/' in u for u in urls),urls
   if out is not None:page.locator('.maplibre-host').screenshot(path=str(out/f'fresh-default-pbf-{w}.png'))
   # Explicit server-map URL is not auto-redirected. No API save/activation.
   page.goto(base+'/studio?project=&lang=ru');page.wait_for_function("document.querySelector('#health')!==null",timeout=30000)
   assert urllib.parse.parse_qs(urllib.parse.urlparse(page.url).query,keep_blank_values=True).get('project')==['']
   assert not errors,errors;page.close()
  browser.close()
 assert count()['direct']==0,count()
 print('TEGOLA_FRESH_BROWSER_PASS initial unscoped URL selected verified project; desktop/mobile native PNG and actual raw PBF, explicit server map unchanged',flush=True)

sql(f'''CREATE SCHEMA {SCHEMA};
CREATE TABLE {SCHEMA}.planet_osm_polygon(id text NOT NULL,name text NOT NULL,kind text NOT NULL,category text NOT NULL,tags jsonb NOT NULL,label_priority integer NOT NULL,overview text NOT NULL,way geometry(MultiPolygon,3857) NOT NULL);
CREATE TABLE {SCHEMA}.planet_osm_line(id text NOT NULL,name text NOT NULL,kind text NOT NULL,category text NOT NULL,tags jsonb NOT NULL,label_priority integer NOT NULL,overview text NOT NULL,way geometry(MultiLineString,3857) NOT NULL);
CREATE TABLE {SCHEMA}.planet_osm_point(id text NOT NULL,name text NOT NULL,kind text NOT NULL,category text NOT NULL,tags jsonb NOT NULL,label_priority integer NOT NULL,overview text NOT NULL,way geometry(Point,3857) NOT NULL);
INSERT INTO {SCHEMA}.planet_osm_polygon VALUES ('1','Forest','green','forest','{{}}',10,'yes',ST_Multi(ST_Transform(ST_MakeEnvelope(37.616,54.186,37.625,54.193,4326),3857))),('2','Water','water','water','{{}}',10,'yes',ST_Multi(ST_Transform(ST_MakeEnvelope(37.625,54.190,37.628,54.194,4326),3857)));
INSERT INTO {SCHEMA}.planet_osm_line VALUES ('1','Road','road','primary','{{}}',10,'yes',ST_Multi(ST_Transform(ST_GeomFromText('LINESTRING(37.60 54.19,37.64 54.19)',4326),3857)));
INSERT INTO {SCHEMA}.planet_osm_point VALUES ('1','Place','place','town','{{}}',10,'yes',ST_Transform(ST_SetSRID(ST_MakePoint(37.62,54.19),4326),3857));
CREATE INDEX ON {SCHEMA}.planet_osm_polygon USING gist(way);CREATE INDEX ON {SCHEMA}.planet_osm_line USING gist(way);CREATE INDEX ON {SCHEMA}.planet_osm_point USING gist(way);
GRANT USAGE ON SCHEMA {SCHEMA} TO map_reader;GRANT SELECT ON ALL TABLES IN SCHEMA {SCHEMA} TO map_reader;''')
try:
 with tempfile.TemporaryDirectory() as td:
  root=pathlib.Path(td)
  for name in ('projects','export','cache','ipc','png'):(root/name).mkdir(mode=0o700)
  conf=json.loads((ROOT/'examples/import/config.json').read_text());conf['renderer']='cpu';conf['view']={'lon':37.62,'lat':54.19,'zoom':14};conf['layers']=[l for l in conf['layers'] if l['kind']=='postgis']
  for table in conf['catalog']['sources'][0]['tables']:table['schema']=SCHEMA
  (root/'config.json').write_text(json.dumps(conf));pointer=root/'active';pointer.write_text(GEN)
  gen=root/GEN;gen.mkdir();digest='a'*64;bbox=[37.60,54.186,37.64,54.194]
  (gen/'source.json').write_text(json.dumps({'source_id':'regional','sha256':digest,'actual_node_bbox':bbox,'import_method':'osm2pgsql 2.1.1 Flex / PostGIS (direct three tables)'}));(gen/'manifest.json').write_text(json.dumps({'generation':GEN,'render_mode':'direct','snapshot':{'sha256':digest,'actual_node_bbox':bbox},'inventory':{'relations':[[SCHEMA,'planet_osm_point','r']]}}));(gen/'source.sha256').write_text(digest)

  if os.environ.get('RMS_FRESH_DIAGNOSTIC')=='1':
   # Disposable local fixture only. Capture the helper's own reason without
   # changing the actual helper or native worker handshake.
   import shlex
   helper=root/'diagnostic-helper';helper.write_text('#!/bin/sh\nexec '+shlex.quote(str(HELPER))+' "$@" 2>>'+shlex.quote(str(root/'worker.log'))+'\n');helper.chmod(0o700)
  else:helper=HELPER
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
  env.update(MAP_CONFIG=str(root/'config.json'),MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_PROJECTS_DIR=str(root/'projects'),MAP_REGION_DSN=env['MAP_TILE_TEST_POSTGIS_DSN'],MAP_POSTGIS_FINAL_STATIC_GENERATION=GEN,MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),MAP_TEGOLA_IPC_BINARY=str(helper),MAP_TEGOLA_ACTIVATION='1',MAP_TEGOLA_EXAMPLE_BOOTSTRAP='1',MAP_TEGOLA_EXACT_POINT_PREVIEW='1',MAP_MVT_ENABLE='1',MAP_SHEET_SOURCE_PROVENANCE=str(gen/'source.json'),MAP_SHEET_PROVENANCE_SHA256=digest,MAP_EXAMPLE_SEED_PRESETS='0',MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_EPOCH='tegola-fresh-fixture-v1',MAP_DISK_TILE_CACHE_DIR=str(root/'png'),MAP_DISK_TILE_CACHE_MAX_MIB='256',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
  if os.environ.get('RMS_FRESH_BROWSER')=='1':env['MAP_WEB_DIST']=str(ROOT/'web/dist')
  @contextlib.contextmanager
  def running():
   with (root/'server.log').open('ab') as log:
    proc=subprocess.Popen([str(BIN)],cwd=ROOT,env=env,stdout=log,stderr=log)
    try:
     for _ in range(600):
      assert proc.poll() is None,proc.returncode
      try:
       if obj(base,'/healthz'):break
      except OSError:pass
      time.sleep(.2)
     else:raise AssertionError('startup readiness timeout')
     yield
    finally:
     proc.terminate();proc.wait(timeout=20)
  try:
   assert count()=={'direct':0,'mvt':0}
   with running():first=verified(base,root);assert first[-1]['mvt']>0
   with running():
    second=verified(base,root);assert second==first,(first[0],second[0],first[-1],second[-1])
    if os.environ.get('RMS_FRESH_BROWSER')=='1':browser_verified(base)
   print('TEGOLA_FRESH_EXAMPLE_PASS default saved project, real cold MVT, PNG and PBF warm SQL0, restart same saved bytes and no SQL',first[-1],flush=True)
  except BaseException:
   print((root/'server.log').read_text()[-16000:],file=sys.stderr)
   if (root/'worker.log').exists():print('TEGOLA_FRESH_WORKER_DIAGNOSTIC', (root/'worker.log').read_text()[-4000:],file=sys.stderr)
   raise
finally:sql(f'DROP SCHEMA {SCHEMA} CASCADE')
