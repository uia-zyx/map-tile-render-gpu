#!/usr/bin/env python3
"""Actual compiled saved project -> persistent Go worker -> live Rust PNG/PBF.
Validation-only activation pointer fixture, not the product lifecycle manager.
"""
import contextlib, json, os, pathlib, shutil, socket, subprocess, sys, tempfile, time
from urllib.request import Request,urlopen
from urllib.error import HTTPError
from urllib.parse import urlencode,unquote
from PIL import Image
from playwright.sync_api import sync_playwright
ROOT=pathlib.Path(__file__).resolve().parents[1]
SERVER=pathlib.Path(sys.argv[1]).resolve();GO=pathlib.Path(sys.argv[2]).resolve();CONTAINER=sys.argv[3];OUT=pathlib.Path(sys.argv[4]).resolve();OUT.mkdir(parents=True,exist_ok=True)
def port():
    with socket.socket() as s:s.bind(('127.0.0.1',0));return s.getsockname()[1]
def call(base,method,path,body=None):
    req=Request(base+path,data=json.dumps(body).encode() if body is not None else None,method=method,headers={'Content-Type':'application/json'})
    try:r=urlopen(req,timeout=60)
    except HTTPError as e:r=e
    with r:return r.status,r.read()
def js(base,method,path,body=None,expect=200):
    st,data=call(base,method,path,body);assert st==expect,(path,st,data[:500]);return json.loads(data)
def redact(path,output):
    from urllib.parse import urlsplit
    uri=os.environ['MAP_TILE_TEST_POSTGIS_DSN'];pw=urlsplit(uri).password
    text=path.read_text(errors='replace').replace(uri,'<redacted-uri>')
    if pw:text=text.replace(pw,'<redacted>')
    output.write_text(text)
@contextlib.contextmanager
def process(bin,args,env,path,label,health=None,sock=None):
    with path.open('wb') as log:
        proc=subprocess.Popen([str(bin),*args],cwd=ROOT,env=env,stdout=log,stderr=log)
        try:
            for _ in range(200):
                assert proc.poll() is None,(label,'process exited',proc.returncode)
                if sock and sock.exists():break
                if health:
                    try:
                        with urlopen(health,timeout=2) as res:
                            if res.status==200:break
                    except OSError:pass
                time.sleep(.15)
            else:raise AssertionError((label,'readiness deadline'))
            yield proc
        finally:
            proc.terminate()
            try:proc.wait(timeout=20)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()
            redact(path,OUT/(label+'.log'))
def browser_probe(root,base,project,rev,map_id):
    # Same Rust origin and actual compiler style endpoint; no interception,
    # synthetic tile, CORS proxy or alternate vector reader.
    count_sql="SELECT coalesce(sum(calls),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query ILIKE '%ST_AsMVT%'"
    def query(sql):return subprocess.check_output(['docker','exec',CONTAINER,'psql','-XAt','-U','postgres','-d','map_test','-c',sql],text=True).strip()
    center=json.loads(query("SELECT ST_AsGeoJSON(ST_Transform(ST_Centroid(ST_TileEnvelope(14,5000,5000)),4326))"))['coordinates']
    p=root/'probe';assets=p/'assets';assets.mkdir(parents=True)
    dist=ROOT/'web/node_modules/maplibre-gl/dist'
    for name in ('maplibre-gl.mjs','maplibre-gl-shared.mjs','maplibre-gl-worker.mjs','maplibre-gl.css'):shutil.copyfile(dist/name,assets/name)
    style_url=f'/api/projects/{project}/tegola/style.json?'+urlencode({'map':map_id,'rev':rev})
    (p/'index.html').write_text('<!doctype html><meta charset="utf-8"><link rel="stylesheet" href="/assets/maplibre-gl.css"><style>html,body,#map{width:180px;height:180px;margin:0}</style><div id="map"></div><script type="module">import {Map,setWorkerUrl} from "/assets/maplibre-gl.mjs";setWorkerUrl("/assets/maplibre-gl-worker.mjs");const style=await (await fetch('+json.dumps(style_url)+')).json();const map=new Map({container:"map",style,center:'+json.dumps(center)+',zoom:13,maxZoom:21,fadeDuration:0,renderWorldCopies:false,attributionControl:false});window.bridge={map,ready:false,errors:[]};map.on("error",e=>window.bridge.errors.push(e.error?.message));map.on("idle",()=>window.bridge.ready=true);</script>')
    return p,query,count_sql
def actual_browser(base,query,count_sql):
    from io import BytesIO
    before=query(count_sql)
    with sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path=shutil.which('google-chrome') or shutil.which('chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader'])
        page=browser.new_page(viewport={'width':180,'height':180});urls=[];page.on('request',lambda r:urls.append(r.url));page.goto(base+'/studio')
        pixels=[]
        for z in (14,18,22):
            if z!=14:page.evaluate('(z)=>{window.bridge.ready=false;window.bridge.map.jumpTo({zoom:z-1})}',z)
            page.wait_for_function('window.bridge?.ready',timeout=120000);assert page.evaluate('window.bridge.errors')==[]
            raw=page.locator('#map').screenshot(timeout=120000);(OUT/f'live-maplibre-z{z}.png').write_bytes(raw)
            px=list(Image.open(BytesIO(raw)).convert('RGB').getdata());visible=sum(r>235 and b>235 and g<25 for r,g,b in px);assert visible>100,(z,visible);pixels.append(visible)
        pre=len(urls);page.evaluate("()=>{window.bridge.ready=false;window.bridge.map.setPaintProperty('park:fill','fill-color','#00ff00')}")
        page.wait_for_function('window.bridge.ready',timeout=120000)
        raw=page.locator('#map').screenshot(timeout=120000);(OUT/'live-maplibre-repaint.png').write_bytes(raw)
        assert sum(g>235 and r<25 and b<25 for r,g,b in Image.open(BytesIO(raw)).convert('RGB').getdata())>100
        requests=[u for u in urls if '.pbf?' in u]
        assert requests and all('/14/5000/5000.pbf?' in u for u in requests) and not any('.pbf?' in u for u in urls[pre:]),requests
        assert query(count_sql)==before,'MapLibre shared parent/repaint performed source SQL'
        print('TEGOLA_ACTUAL_LIVE_MAPLIBRE_PASS',pixels,'actual parent only',len(requests),'warm SQL0',flush=True);browser.close()
def run():
    with tempfile.TemporaryDirectory() as td:
        root=pathlib.Path(td)
        for k in ('projects','export','cache','ipc','png'): (root/k).mkdir(mode=0o700)
        conf=root/'config.json'
        conf.write_text(json.dumps({'renderer':'cpu','layers':[],
           'catalog':{'sources':[{'id':'fixture','title':'Read-only fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[
               {'id':'parks','schema':'map_tile_test','table':'tegola_polygons','geometry_column':'geom'},
               {'id':'points','schema':'map_tile_test','table':'tegola_points','geometry_column':'geom'}]}]}}))
        p=port();base=f'http://127.0.0.1:{p}';project='tegola-live';prefix='/api/projects/'+project
        env=os.environ.copy();env.update(MAP_CONFIG=str(conf),MAP_BIND=f'127.0.0.1:{p}',MAP_PROJECTS_DIR=str(root/'projects'),
            MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),
            MAP_TEGOLA_EXTERNAL_REVISIONS_JSON='{"fixture":"fixture-v1"}',MAP_MVT_ENABLE='1',
            MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_DIR=str(root/'png'),MAP_DISK_TILE_CACHE_EPOCH='tegola-live-fixture-v1',
            MAP_DISK_TILE_CACHE_MAX_MIB='256',MAP_DISK_TILE_CACHE_TTL_SECS='3600',MAP_TILEJSON_ORIGIN=base,MAP_NOMINATIM_ENDPOINT='')
        draft={'title':'Actual Tegola live','sources':[{'kind':'catalog','id':'parks','source_id':'fixture','table_id':'parks'},{'kind':'catalog','id':'points','source_id':'fixture','table_id':'points'}],
            'nodes':[{'kind':'layer','id':'park','title':'Park','source_id':'parks','filter':{'op':'eq','column':'active','value':True},'min_zoom':0,'max_zoom':22,'style':{'generalize':False,'fill':[1,0,1,1],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0}},
                     {'kind':'layer','id':'park-outline','title':'Park latent','source_id':'parks','filter':{'op':'eq','column':'active','value':True},'visible':False,'min_zoom':18,'max_zoom':22,'style':{'generalize':False,'fill':[0,0,0,0],'stroke':[0,1,0,1],'point':[0,0,0,0],'width':2,'radius':0}},
                     {'kind':'layer','id':'point','title':'Point','source_id':'points','filter':{'op':'eq','column':'active','value':True},'min_zoom':0,'max_zoom':22,'style':{'generalize':False,'fill':[0,0,0,0],'stroke':[0,0,0,0],'point':[1,1,0,1],'width':0,'radius':4}}]}
        with process(SERVER,[],env,root/'compiler.log','compiler',health=base+'/healthz'):
            js(base,'POST',prefix,{'title':'Actual Tegola live','clone_configured':False})
            saved=js(base,'PUT',prefix,draft);rev=saved['revision'];assert rev
            planned=js(base,'POST',prefix+'/tegola/plan',{'revision':rev,'cache_maxzoom':14})
            assert planned['postgis_leaves']==3 and planned['query_groups']==2 and planned['compile_ready'] and planned['maplibre_style_compatible'],planned
            prepared=js(base,'POST',prefix+'/tegola/prepare',{'revision':rev,'cache_maxzoom':14});assert not prepared['active']
            assert not js(base,'GET',prefix+'/tegola/status')['selected']
            m=prepared['map'];bundle=root/'export'/project/m;manifest=bundle/'export.json'
            assert manifest.exists() and not (root/'export'/project/'active.json').exists()
            assert env['MAP_TILE_TEST_POSTGIS_DSN'] not in manifest.read_text() and env['MAP_TILE_TEST_POSTGIS_DSN'] not in (bundle/'tegola.toml').read_text()
        socket_path=root/'ipc'/(m+'.sock')
        goenv=env.copy();goenv.update(TEGOLA_PG_URI=env['MAP_TILE_TEST_POSTGIS_DSN'],TEGOLA_CACHE_PATH=str(root/'cache'))
        pointer=root/'export'/project/'active.json'
        # TEST ONLY: the product manager must probe worker/native bytes before
        # publishing this pointer. Here first real PNG is the cold witness.
        tmp=pointer.with_suffix('.tmp');tmp.write_text(json.dumps({'format':'rms-tegola-active-v1','project':project,'map':m,'style_revision':rev,'data_revision':'fixture-v1'}));os.chmod(tmp,0o600);os.replace(tmp,pointer)
        checker=[sys.executable,str(ROOT/'tests/tegola_live_project_http.py'),base,project,rev,str(manifest),str(root/'cache'),CONTAINER,'park,point',str(OUT)]
        with process(GO,['--export',str(bundle),'--socket',str(socket_path),'--workers','4'],goenv,root/'go.log','go',sock=socket_path):
            with process(SERVER,[],env,root/'server-cold.log','server-cold',health=base+'/healthz'):
                status=js(base,'GET',prefix+'/tegola/status');assert status['selected'] and status['available'] and status['map']==m,status
                subprocess.run(checker,check=True)
                style=js(base,'GET',prefix+f'/tegola/style.json?map={m}&rev={rev}')
                tilejson=js(base,'GET',prefix+f'/tegola/tilejson.json?map={m}&rev={rev}')
                assert tilejson['tileSize']==256 and tilejson['maxzoom']==14 and tilejson['tiles'][0].startswith(base),tilejson
                source=style['sources']['map-data'];assert source['url'].startswith('data:application/json,'),source
                assert json.loads(unquote(source['url'].split(',',1)[1]))==tilejson,'style source uses wrong native XYZ tile size'
                (OUT/'actual-style.json').write_text(json.dumps(style));(OUT/'actual-tilejson.json').write_text(json.dumps(tilejson))
            probe,query,count_sql=browser_probe(root,base,project,rev,m);browser_env=env.copy();browser_env['MAP_WEB_DIST']=str(probe)
            with process(SERVER,[],browser_env,root/'server-browser.log','server-browser',health=base+'/healthz'):
                actual_browser(base,query,count_sql)
        assert not socket_path.exists()
        with process(SERVER,[],env,root/'server-warm.log','server-warm',health=base+'/healthz'):
            subprocess.run(checker+['--warm','--invalidate-pointer',str(pointer)],check=True)
        print('TEGOLA_ACTUAL_COMPILER_LIVE_PASS compiled saved project, real cold PNG and same raw proof PBF, restart offline, stale pointer fenced',flush=True)
if __name__=='__main__':run()
