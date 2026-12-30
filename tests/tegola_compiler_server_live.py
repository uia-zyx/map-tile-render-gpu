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
    count_sql="SELECT coalesce(sum(calls),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query ILIKE '%ST_AsMVT(%'"
    def query(sql):return subprocess.check_output(['docker','exec',CONTAINER,'psql','-XAt','-U','postgres','-d','map_test','-c',sql],text=True).strip()
    center=json.loads(query("SELECT ST_AsGeoJSON(ST_Transform(ST_Centroid(ST_TileEnvelope(14,5000,5000)),4326))"))['coordinates']
    p=root/'probe';assets=p/'assets';assets.mkdir(parents=True,exist_ok=True)
    dist=ROOT/'web/node_modules/maplibre-gl/dist'
    for name in ('maplibre-gl.mjs','maplibre-gl-shared.mjs','maplibre-gl-worker.mjs','maplibre-gl.css'):shutil.copyfile(dist/name,assets/name)
    style_url=f'/api/projects/{project}/tegola/style.json?'+urlencode({'map':map_id,'rev':rev})
    (p/'index.html').write_text('<!doctype html><meta charset="utf-8"><link rel="stylesheet" href="/assets/maplibre-gl.css"><style>html,body,#map{width:180px;height:180px;margin:0}</style><div id="map"></div><script type="module">import {Map,setWorkerUrl} from "/assets/maplibre-gl.mjs";setWorkerUrl("/assets/maplibre-gl-worker.mjs");const style=await (await fetch('+json.dumps(style_url)+')).json();const map=new Map({container:"map",style,center:'+json.dumps(center)+',zoom:13,maxZoom:21,fadeDuration:0,renderWorldCopies:false,attributionControl:false});window.bridge={map,ready:false,errors:[]};map.on("error",e=>window.bridge.errors.push(e.error?.message));map.on("idle",()=>window.bridge.ready=true);</script>')
    return p,query,count_sql
def actual_browser(base,query,count_sql,expect_membership=False):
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
            if expect_membership and z==14:
                cyan=sum(r<25 and 170<g<240 and b>235 for r,g,b in px)
                assert 100<visible<10000 and cyan>10000,(visible,cyan)

        pre=len(urls);page.evaluate("()=>{window.bridge.ready=false;window.bridge.map.setPaintProperty('park:fill','fill-color','#00ff00')}")
        page.wait_for_function('window.bridge.ready',timeout=120000)
        raw=page.locator('#map').screenshot(timeout=120000);(OUT/'live-maplibre-repaint.png').write_bytes(raw)
        assert sum(g>235 and r<25 and b<25 for r,g,b in Image.open(BytesIO(raw)).convert('RGB').getdata())>100
        requests=[u for u in urls if '.pbf?' in u]
        assert requests and all('/14/5000/5000.pbf?' in u for u in requests) and not any('.pbf?' in u for u in urls[pre:]),requests
        assert query(count_sql)==before,'MapLibre shared parent/repaint performed source SQL'
        print('TEGOLA_ACTUAL_LIVE_MAPLIBRE_PASS',pixels,'actual parent only',len(requests),'warm SQL0',flush=True);browser.close()
def subset_wire(raw):
    # Independent protobuf framing, retaining exact geometry and typed value
    # bytes; unused dictionary entries are inspected separately.
    import gzip
    body=gzip.decompress(raw) if raw.startswith(b'\x1f\x8b') else raw
    def varint(buf,i):
        n=0
        for shift in range(0,70,7):
            b=buf[i];i+=1;n|=(b&127)<<shift
            if b<128:return n,i
        raise AssertionError('oversized protobuf varint')
    def fields(buf):
        i=0
        while i<len(buf):
            tag,i=varint(buf,i);f,w=tag>>3,tag&7
            if w==0:val,i=varint(buf,i)
            else:
                size=8 if w==1 else 4 if w==5 else None
                if size is None:assert w==2;size,i=varint(buf,i)
                val=buf[i:i+size];assert len(val)==size;i+=size
            yield f,w,val
    def packed(buf):
        out=[];i=0
        while i<len(buf):v,i=varint(buf,i);out.append(v)
        return out
    layers={}
    for f,w,layer in fields(body):
        assert (f,w)==(3,2)
        d=list(fields(layer));name=next(v.decode() for k,t,v in d if k==1)
        keys=[v.decode() for k,t,v in d if k==3];values=[v for k,t,v in d if k==4];features=[]
        for k,t,v in d:
            if k!=2:continue
            bits=list(fields(v));tags=next((packed(b) for fid,_,b in bits if fid==2),[])
            props={keys[tags[i]]:values[tags[i+1]] for i in range(0,len(tags),2)}
            identity=tuple(sorted((fid,w,b) for fid,w,b in bits if fid!=2))
            member=next(v.decode() for f,w,v in fields(props['__rms_members']) if (f,w)==(1,2))
            features.append((identity,member,props))
        layers[name]=(keys,values,features)
    return layers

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
            MAP_TEGOLA_EXTERNAL_REVISIONS_JSON='{"fixture":"fixture-v1"}',MAP_TEGOLA_PROJECT_FIELDS_JSON='{"project/query-live/park":["title","score","flag","zero","nullable","wide"]}',MAP_MVT_ENABLE='1',MAP_SAVED_SQL='1',
            MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_DIR=str(root/'png'),MAP_DISK_TILE_CACHE_EPOCH='tegola-live-fixture-v1',
            MAP_DISK_TILE_CACHE_MAX_MIB='256',MAP_DISK_TILE_CACHE_TTL_SECS='3600',MAP_TILEJSON_ORIGIN=base,MAP_NOMINATIM_ENDPOINT='',MAP_MBTILES_EXPORT_RESERVE_BYTES=str(64*1024**2))
        draft={'title':'Actual Tegola live','sources':[{'kind':'catalog','id':'parks','source_id':'fixture','table_id':'parks'},{'kind':'catalog','id':'points','source_id':'fixture','table_id':'points'}],
            'nodes':[{'kind':'layer','id':'park','title':'Park','source_id':'parks','filter':{'op':'eq','column':'active','value':True},'min_zoom':0,'max_zoom':22,'style':{'generalize':False,'fill':[1,0,1,1],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0}},
                     {'kind':'layer','id':'park-outline','title':'Park latent','source_id':'parks','filter':{'op':'eq','column':'active','value':True},'visible':False,'min_zoom':18,'max_zoom':22,'style':{'generalize':False,'fill':[0,0,0,0],'stroke':[0,1,0,1],'point':[0,0,0,0],'width':2,'radius':0}},
                     {'kind':'layer','id':'point','title':'Point','source_id':'points','filter':{'op':'eq','column':'active','value':True},'min_zoom':0,'max_zoom':22,'style':{'generalize':False,'fill':[0,0,0,0],'stroke':[0,0,0,0],'point':[1,1,0,1],'width':0,'radius':4}}]}
        # Production activation endpoint starts the persistent worker and
        # validates one real tile before publishing the pointer.
        probe_root=root/'probe';probe_root.mkdir();(probe_root/'index.html').write_text('<!doctype html><title>Preparing actual map</title>')
        env.update(MAP_TEGOLA_ACTIVATION='1',MAP_TEGOLA_IPC_BINARY=str(GO),MAP_WEB_DIST=str(probe_root),MAP_TEGOLA_MAX_WORKERS='2')
        def sql_count():
            sql="SELECT coalesce(sum(calls),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query ILIKE '%ST_AsMVT%'"
            return int(subprocess.check_output(['docker','exec',CONTAINER,'psql','-XAt','-U','postgres','-d','map_test','-c',sql],text=True).strip())
        with process(SERVER,[],env,root/'server-cold.log','server-cold',health=base+'/healthz'):
            js(base,'POST',prefix,{'title':'Actual Tegola live','clone_configured':False})
            saved=js(base,'PUT',prefix,draft);rev=saved['revision'];assert rev
            # Private SELECT metadata preflight: genuine PostgreSQL/PostGIS
            # CTE, spatial JOIN, expression output and immutable source lineage.
            query={"source_id":"fixture","sql":"WITH points AS (SELECT p.geom,p.name,p.rank FROM map_tile_test.tegola_points p WHERE p.active) SELECT points.geom AS shape,upper(points.name) AS title,points.rank * 2 AS score FROM points JOIN map_tile_test.tegola_polygons a ON ST_Intersects(points.geom,a.geom) WHERE a.active","geometry":{"column":"shape","srid":3857,"geometry_type":"Point","fields":{"title":"String","score":"Number"}}}
            endpoint=prefix+'/saved-select/validate';prior=sql_count()
            verified=js(base,'POST',endpoint,query);assert verified['validated'] and not verified['saved'] and not verified['render_ready'] and verified['data_revision']=='fixture-v1',verified
            assert verified['fields']=={'score':'Number','title':'String'} and len(verified['source_fingerprint'])==64
            assert js(base,'POST',endpoint,query)['source_fingerprint']==verified['source_fingerprint']
            changed={**query,'sql':query['sql'].replace('rank * 2','rank * 3')};assert js(base,'POST',endpoint,changed)['source_fingerprint']!=verified['source_fingerprint']
            for rejected in [{**query,'source_id':'unknown'}, {**query,'sql':'DELETE FROM map_tile_test.tegola_points'}, {**query,'sql':'SELECT geom AS shape FROM map_tile_test.tegola_dense'}, {**query,'sql':'SELECT geom AS shape,pg_sleep(1) AS title,rank AS score FROM map_tile_test.tegola_points'}, {**query,'geometry':{**query['geometry'],'fields':{'score':'String'}}}]:
                code,body=call(base,'POST',endpoint,rejected);assert 400<=code<500,(code,body[:500]);assert env['MAP_TILE_TEST_POSTGIS_DSN'].encode() not in body
            assert sql_count()==prior
            print('SAVED_SELECT_API_PASS actual restricted PostgreSQL SELECT metadata/CTE/JOIN; stable changed-query lineage; unauthorized/DDL/type/volatile rejection; no MVT materialization or save',flush=True)
            # Save a fresh query-backed polygon source, including output-based
            # typed false, zero and nullable predicates. Submitted stamps are
            # deliberately false; the server must replace them.
            qp='/api/projects/query-live'
            query_source={'kind':'query','id':'query','source_id':'fixture','sql':"WITH points AS (SELECT p.geom,p.rank,p.name,p.active FROM map_tile_test.tegola_points p WHERE p.active) SELECT a.geom AS shape,upper(points.name) AS title,points.rank * 2 AS score,NOT points.active AS flag,points.rank * 0 AS zero,4294967297 AS wide,CASE WHEN points.rank < 0 THEN points.name ELSE NULL END AS nullable FROM points JOIN map_tile_test.tegola_polygons a ON ST_Intersects(points.geom,a.geom) WHERE a.active",'geometry':{'column':'shape','srid':3857,'geometry_type':'Polygon','fields':{'title':'String','score':'Number','flag':'Boolean','zero':'Number','nullable':'String','wide':'Number'}},'source_fingerprint':'a'*64,'data_revision':'caller-invented'}
            query_layer={'kind':'layer','id':'park','title':'Query output','source_id':'query','filter':{'op':'and','children':[{'op':'eq','column':'flag','value':False},{'op':'eq','column':'zero','value':0},{'op':'is_null','column':'nullable'},{'op':'eq','column':'wide','value':4294967297}]},'style':{'generalize':False,'fill':[1,0,1,1],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0}}
            qdraft={'title':'Saved SQL live','sources':[query_source],'nodes':[query_layer]}
            js(base,'POST',qp,{'title':qdraft['title'],'clone_configured':False})
            qsaved=js(base,'PUT',qp,qdraft);qrev=qsaved['revision'];stamp=qsaved['active']['sources'][0]
            assert stamp['source_fingerprint']!='a'*64 and stamp['data_revision']=='fixture-v1',stamp
            params=urlencode({'layers':'park','renderer':'cpu'})
            status,body=call(base,'GET',qp+'/composite/14/5000/5000.png?'+params)
            assert status>=400 and sql_count()==prior,(status,body[:300])
            qplan=js(base,'POST',qp+'/tegola/plan',{'revision':qrev,'cache_maxzoom':14})
            assert qplan['compile_ready'] and qplan['maplibre_style_compatible'] and qplan['query_groups']==1,qplan
            qact=js(base,'POST',qp+'/tegola/activate',{'revision':qrev,'cache_maxzoom':14,'probe':[14,5000,5000],'allow_quantized_preview':True})
            qmap=qact['map'];assert qact['active'] and sql_count()==prior+1,qact
            status,body=call(base,'GET',qp+'/composite/14/5000/5000.png?'+params);assert status==200,(status,body[:300])
            from io import BytesIO
            assert sum(r>235 and b>235 and g<25 for r,g,b in Image.open(BytesIO(body)).convert('RGB').getdata())>100
            qtile=lambda x,rev,mapid:call(base,'GET',qp+f'/tegola/tiles/14/{x}/5000.pbf?'+urlencode({'map':mapid,'rev':rev}))
            raw=qtile(5000,qrev,qmap);assert raw[0]==200 and len(raw[1])>20 and sql_count()==prior+1
            # Materialize the exact already-cached portable tile into standard
            # indexed MBTiles: no source SQL at all on this warm export.
            import math,sqlite3
            def tile_lon(x):return x/2**14*360-180
            def tile_lat(y):return math.degrees(math.atan(math.sinh(math.pi*(1-2*y/2**14))))
            archive_request={"revision":qrev,"bounds":[tile_lon(5000.25),tile_lat(5000.75),tile_lon(5000.75),tile_lat(5000.25)],"minzoom":14,"maxzoom":14,"max_bytes":64*1024**2}
            endpoint=qp+'/mbtiles/export'
            before_archive=sql_count()
            assert js(base,'POST',endpoint+'/plan',archive_request)['total']==1
            job=js(base,'POST',endpoint,archive_request)
            for _ in range(150):
                exported=js(base,'GET',endpoint)
                if exported['state'] not in ('running','publishing'):break
                time.sleep(.2)
            assert exported['state']=='complete' and exported['done']==exported['total']==1,exported
            archive=root/'projects'/'.mbtiles-exports'/'query-live'/job['id']/'map.mbtiles'
            with sqlite3.connect(archive.as_uri()+'?mode=ro',uri=True) as db:
                metadata=dict(db.execute('SELECT name,value FROM metadata'))
                assert metadata['format']=='pbf' and metadata['scheme']=='tms'
                assert metadata['rustmap_data_revision']=='fixture-v1' and metadata['rustmap_native_lossless']=='false'
                row=db.execute('SELECT zoom_level,tile_column,tile_row,tile_data FROM tiles').fetchone()
                assert row[:3]==(14,5000,2**14-1-5000) and row[3]==raw[1]
                assert db.execute('PRAGMA quick_check').fetchall()==[('ok',)]
            status,download=call(base,'GET',endpoint+'/'+job['id'])
            assert status==200 and download==archive.read_bytes()
            assert sql_count()==before_archive
            # A separate native renderer with no configured SQL or Tegola
            # producer must be able to consume the published MBTiles itself.
            offline_port=port();offline_base=f'http://127.0.0.1:{offline_port}'
            offline_config=root/'offline-export.json';meta_layer=json.loads(metadata['json'])['vector_layers'][0]
            offline_config.write_text(json.dumps({'renderer':'cpu','layers':[{'id':'archived','title':'Archived query','kind':'vector','path':str(archive),
                'vector_mbtiles':{'layer':meta_layer['id'],'fields':list(meta_layer['fields'])},'min_zoom':14,'max_zoom':14,
                'style':query_layer['style']}]}))
            offline_env={k:v for k,v in env.items() if not k.startswith('MAP_TEGOLA_') and k not in ('MAP_TILE_TEST_POSTGIS_DSN','MAP_PROJECTS_DIR','MAP_DISK_TILE_CACHE_DIR')}
            offline_env.update(MAP_CONFIG=str(offline_config),MAP_BIND=f'127.0.0.1:{offline_port}',MAP_TILEJSON_ORIGIN=offline_base,MAP_DISK_TILE_CACHE_MODE='off')
            with process(SERVER,[],offline_env,root/'archive-offline.log','archive-offline',health=offline_base+'/healthz'):
                layers=js(offline_base,'GET','/layers');assert len(layers)==1 and layers[0]['vector_tile_layer']==meta_layer['id']
                status,png=call(offline_base,'GET','/tiles/archived/14/5000/5000.png')
                assert status==200 and sum(r>235 and b>235 and g<25 for r,g,b in Image.open(BytesIO(png)).convert('RGB').getdata())>100
                status,png=call(offline_base,'GET','/tiles/archived/14/5001/5000.png');assert status==200
                assert not any(r>235 and b>235 and g<25 for r,g,b in Image.open(BytesIO(png)).convert('RGB').getdata())
            assert sql_count()==before_archive
            print('TEGOLA_MBTILES_EXPORT_PASS indexed standard TMS archive and exact PBF bytes, independent native offline reader, warm SQL0',flush=True)
            qbrowser,qget,qcount=browser_probe(root,base,'query-live',qrev,qmap);actual_browser(base,qget,qcount)
            qdraft['nodes'][0]['style']['fill']=[0,1,0,1]
            painted=js(base,'PUT',qp,qdraft);paintrev=painted['revision']
            assert qtile(5000,paintrev,qmap)==raw and sql_count()==prior+1
            # Changed SQL never reads the old fingerprint's materialized data.
            qdraft['sources'][0]['sql']=query_source['sql'].replace('rank * 2','rank * 3')
            changed=js(base,'PUT',qp,qdraft);changedrev=changed['revision']
            assert changed['active']['sources'][0]['source_fingerprint']!=stamp['source_fingerprint']
            assert qtile(5000,changedrev,qmap)[0]>=400 and sql_count()==prior+1
            qnew=js(base,'POST',qp+'/tegola/activate',{'revision':changedrev,'cache_maxzoom':14,'probe':[14,5000,5000],'allow_quantized_preview':True})
            assert qnew['map']!=qmap and sql_count()==prior+2
            print('SAVED_QUERY_RENDER_PASS actual saved CTE/JOIN, server stamp, typed false/zero/null/int64 filter, native PNG and PBF/MapLibre, paint-only same map, SQL change new map',flush=True)

            planned=js(base,'POST',prefix+'/tegola/plan',{'revision':rev,'cache_maxzoom':14})
            assert planned['postgis_leaves']==3 and planned['query_groups']==2 and planned['compile_ready'] and planned['maplibre_style_compatible'],planned
            prepared=js(base,'POST',prefix+'/tegola/prepare',{'revision':rev,'cache_maxzoom':14});assert not prepared['active']
            assert not js(base,'GET',prefix+'/tegola/status')['selected']
            m=prepared['map'];bundle=root/'export'/project/m;manifest=bundle/'export.json';pointer=root/'export'/project/'active.json'
            assert manifest.exists() and not pointer.exists()
            assert env['MAP_TILE_TEST_POSTGIS_DSN'] not in manifest.read_text() and env['MAP_TILE_TEST_POSTGIS_DSN'] not in (bundle/'tegola.toml').read_text()
            before=sql_count()
            # Negative gate: no explicit approximate preview acknowledgement,
            # no worker or active pointer.
            js(base,'POST',prefix+'/tegola/activate',{'revision':rev,'cache_maxzoom':14,'probe':[14,5000,5000]},expect=403)
            assert not pointer.exists() and sql_count()==before
            activated=js(base,'POST',prefix+'/tegola/activate',{'revision':rev,'cache_maxzoom':14,'probe':[14,5000,5000],'allow_quantized_preview':True})
            assert activated['active'] and activated['map']==m and activated['readiness']['anchor']==[14,5000,5000] and sql_count()-before==1,activated
            (OUT/'activation.json').write_text(json.dumps(activated))
            status=js(base,'GET',prefix+'/tegola/status');assert status['selected'] and status['available'] and status['map']==m,status
            socket_path=root/'ipc'/(m+'.sock');assert socket_path.exists() and pointer.exists()
            checker=[sys.executable,str(ROOT/'tests/tegola_live_project_http.py'),base,project,rev,str(manifest),str(root/'cache'),CONTAINER,'park,point',str(OUT)]
            subprocess.run(checker+['--prepared'],check=True)
            style=js(base,'GET',prefix+f'/tegola/style.json?map={m}&rev={rev}')
            tilejson=js(base,'GET',prefix+f'/tegola/tilejson.json?map={m}&rev={rev}')
            assert tilejson['tileSize']==256 and tilejson['maxzoom']==14 and tilejson['tiles'][0].startswith(base),tilejson
            source=style['sources']['map-data'];assert source['url'].startswith('data:application/json,'),source
            assert json.loads(unquote(source['url'].split(',',1)[1]))==tilejson
            (OUT/'actual-style.json').write_text(json.dumps(style));(OUT/'actual-tilejson.json').write_text(json.dumps(tilejson))
            probe,query,count_sql=browser_probe(root,base,project,rev,m);actual_browser(base,query,count_sql)
        # Linux parent-death cleanup must stop only managed helper and retain
        # committed verified bytes for an offline restart.
        for _ in range(100):
            if not socket_path.exists():break
            time.sleep(.15)
        assert not socket_path.exists(),'managed worker socket remained after server exit'
        with process(SERVER,[],env,root/'server-warm.log','server-warm',health=base+'/healthz') as server:
            subprocess.run(checker+['--warm','--invalidate-pointer',str(pointer)],check=True)
            assert not socket_path.exists(),'warm verified cache unnecessarily restarted helper'
            # Real saved paint edit, no source metadata rebuild/cache query or
            # producer startup, same immutable map and raw tile bytes.
            q=lambda r,mid=m:'?'+urlencode({'map':mid,'rev':r})
            tile=lambda x,y,r,mid=m:call(base,'GET',prefix+f'/tegola/tiles/14/{x}/{y}.pbf'+q(r,mid))
            before=sql_count();raw=tile(5000,5000,rev);assert raw[0]==200
            draft['nodes'][0]['style']['fill']=[0,1,1,1]
            repaint=js(base,'PUT',prefix,draft);paint_rev=repaint['revision'];assert paint_rev!=rev
            status=js(base,'GET',prefix+'/tegola/status');assert status['available'] and status['map']==m and status['style_revision']==paint_rev,status
            assert tile(5000,5000,paint_rev)==raw and sql_count()==before and not socket_path.exists()
            style=js(base,'GET',prefix+'/tegola/style.json'+q(paint_rev));assert next(v for v in style['layers'] if v['id']=='park:fill')['paint']['fill-color']=='#00ffff'
            active_before=pointer.read_bytes()
            js(base,'POST',prefix+'/tegola/activate',{'revision':paint_rev,'cache_maxzoom':14,'probe':[14,16384,5000],'allow_quantized_preview':True},expect=400)
            assert pointer.read_bytes()==active_before and sql_count()==before and not socket_path.exists()
            # Cold miss lazily starts one persistent supervised worker. Several
            # clients share one actual request, then abrupt loss leaves the
            # already committed warm bytes accessible without restarting.
            from concurrent.futures import ThreadPoolExecutor
            import signal
            def children():
                found=set()
                for f in pathlib.Path(f'/proc/{server.pid}/task').glob('*/children'):
                    try:found.update(int(v) for v in f.read_text().split())
                    except FileNotFoundError:pass
                return {pid for pid in found if pathlib.Path(f'/proc/{pid}/exe').exists() and pathlib.Path(f'/proc/{pid}/exe').resolve()==GO}
            with ThreadPoolExecutor(max_workers=8) as pool:results=list(pool.map(lambda _:tile(5001,5000,paint_rev),range(8)))
            assert all(v==results[0] and v[0]==200 for v in results) and sql_count()==before+1 and socket_path.exists()
            pids=children();assert len(pids)==1,pids;os.kill(next(iter(pids)),signal.SIGKILL)
            for _ in range(100):
                if not children():break
                time.sleep(.1)
            assert not children();assert tile(5001,5000,paint_rev)==results[0] and sql_count()==before+1 and not children()
            with ThreadPoolExecutor(max_workers=8) as pool:again=list(pool.map(lambda _:tile(5002,5000,paint_rev),range(8)))
            assert all(v==again[0] and v[0]==200 for v in again) and sql_count()==before+2 and len(children())==1
            # Physical policy change creates a new generation only after its
            # actual ready probe; old proof survives and old worker retires.
            old_proof=root/'cache'/m/'14'/'5000'/'5000.rms-proof.json';old_bytes=old_proof.read_bytes();old_pid=next(iter(children()))
            moved=js(base,'POST',prefix+'/tegola/activate',{'revision':paint_rev,'cache_maxzoom':18,'probe':[18,80008,80008],'allow_quantized_preview':True})
            assert moved['map']!=m and moved['readiness']['anchor']==[18,80008,80008] and old_proof.read_bytes()==old_bytes and sql_count()==before+3
            for _ in range(100):
                if old_pid not in children():break
                time.sleep(.5)
            assert old_pid not in children() and len(children())==1 and old_proof.read_bytes()==old_bytes
            assert json.loads(pointer.read_bytes())['map']==moved['map']
            # Nine additional project palettes exceed the two-process cap.
            # Idle LRU eviction must leave all previously verified bytes and
            # active pointers intact. Warm reads never resurrect old helpers.
            palette_maps=[];palette_sql=sql_count()
            for i in range(9):
                slug=f'tegola-palette-{i}';pp='/api/projects/'+slug
                js(base,'POST',pp,{'title':slug,'clone_configured':False})
                new=js(base,'PUT',pp,draft)['revision']
                activation=js(base,'POST',pp+'/tegola/activate',{'revision':new,'cache_maxzoom':14,'probe':[14,5000,5000],'allow_quantized_preview':True})
                assert activation['active'] and len(children())<=2
                palette_maps.append((pp,new,activation['map']))
            assert sql_count()-palette_sql==9 and len(children())==2
            before_warm=children();before_sql=sql_count()
            for pp,new,map_id in palette_maps:
                url=pp+'/tegola/tiles/14/5000/5000.pbf?'+urlencode({'map':map_id,'rev':new})
                code,data=call(base,'GET',url);assert code==200 and data==(root/'cache'/map_id/'14'/'5000'/'5000').read_bytes()
            assert children()==before_warm and sql_count()==before_sql
            pp,new,map_id=palette_maps[0]
            url=pp+'/tegola/tiles/14/5001/5000.pbf?'+urlencode({'map':map_id,'rev':new})
            with ThreadPoolExecutor(max_workers=8) as pool:reads=list(pool.map(lambda _:call(base,'GET',url),range(8)))
            assert all(v==reads[0] and v[0]==200 for v in reads) and len(children())==2 and sql_count()==before_sql+1
            (OUT/'managed-worker-lru.json').write_text(json.dumps({'palette_projects':9,'worker_cap':2,'cold_sql':9,'warm_sql':0,'controlled_restart_sql':1,'active_pointers_retained':True,'worker_count':len(children())}))
            (OUT/'managed-lifecycle.json').write_text(json.dumps({'paint_map_same':True,'paint_source_sql':0,'invalid_pointer_unchanged':True,'eight_cold_calls_sql':1,'warm_after_kill_sql':0,'controlled_restart_sql':1,'replacement_probe_sql':1,'old_worker_retired':True,'old_proof_preserved':True,'new_map':moved['map']}))
            # Saved source authority and immutable query map survive restart.
            qb=sql_count();ready=qtile(5000,changedrev,qnew['map']);assert ready[0]==200 and sql_count()==qb
            unseen=qtile(5003,changedrev,qnew['map']);assert unseen[0]==200 and sql_count()==qb+1
            assert qtile(5003,changedrev,qnew['map'])==unseen and sql_count()==qb+1
            qdraft['nodes'][0]['filter']['children'].append({'op':'eq','column':'score','value':21})
            filtered=js(base,'PUT',qp,qdraft);f_rev=filtered['revision']
            assert qtile(5000,f_rev,qnew['map'])[0]>=400
            f_act=js(base,'POST',qp+'/tegola/activate',{'revision':f_rev,'cache_maxzoom':14,'probe':[14,5000,5000],'allow_quantized_preview':True})
            assert f_act['map']!=qnew['map']
            print('SAVED_QUERY_RESTART_PASS immutable ready parent SQL0, unseen actual parent one controlled query',flush=True)
        # Actual managed physical polygon union; distinct logical filters
        # must render only their own rows in native PNG and MapLibre.
        if os.environ.get('MAP_POSTGIS_FINAL_STATIC_GENERATION'):
            managed_root=root/'membership';managed_root.mkdir();probe=managed_root/'probe';probe.mkdir();(probe/'index.html').write_text('<!doctype html><title>Managed membership</title>')
            conf=managed_root/'config.json';schema='map_region_'+os.environ['MAP_POSTGIS_FINAL_STATIC_GENERATION']
            conf.write_text(json.dumps({'renderer':'cpu','layers':[],'catalog':{'sources':[{'id':'regional','title':'Managed fixture','dsn_env':'MAP_REGION_DSN','tables':[{'id':'areas','schema':schema,'table':'planet_osm_polygon','geometry_column':'way'}]}]}}))
            env2=env.copy();env2.update(MAP_CONFIG=str(conf),MAP_WEB_DIST=str(probe));pp='/api/projects/tegola-membership-live'
            def fill(rgba):return {'generalize':False,'fill':rgba,'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0}
            managed_draft={'title':'Shared physical source','sources':[{'kind':'catalog','id':'areas','source_id':'regional','table_id':'areas'}],
                'nodes':[{'kind':'layer','id':'forest','title':'Forest','source_id':'areas','filter':{'op':'eq','column':'kind','value':'green'},'min_zoom':0,'max_zoom':22,'style':fill([0,.8,1,1])},
                         {'kind':'layer','id':'park','title':'Building','source_id':'areas','filter':{'op':'eq','column':'kind','value':'building'},'min_zoom':0,'max_zoom':22,'style':fill([1,0,1,1])}]}
            with process(SERVER,[],env2,root/'membership.log','membership',health=base+'/healthz'):
                js(base,'POST',pp,{'title':'Shared physical source','clone_configured':False});rv=js(base,'PUT',pp,managed_draft)['revision']
                plan=js(base,'POST',pp+'/tegola/plan',{'revision':rv,'cache_maxzoom':14});assert plan['compile_ready'] and plan['query_groups']==1 and plan['postgis_leaves']==2,plan
                before=sql_count();activated=js(base,'POST',pp+'/tegola/activate',{'revision':rv,'cache_maxzoom':14,'probe':[14,5000,5000],'allow_quantized_preview':True});mid=activated['map'];assert sql_count()==before+1
                style=js(base,'GET',pp+'/tegola/style.json?'+urlencode({'map':mid,'rev':rv}));layers=[v for v in style['layers'] if v['id'] in ('park:fill','forest:fill')];assert len(layers)==2 and layers[0]['source-layer']==layers[1]['source-layer'] and layers[0]['filter']!=layers[1]['filter']
                from io import BytesIO
                for leaf in ('park','forest'):
                    status,raw=call(base,'POST',pp+'/composite/18/80004/80008.png',{'layers':[{'id':leaf}],'renderer':'cpu','recover_sources':True});assert status==200,(leaf,status,raw[:400]);(OUT/f'positive-member-{leaf}.png').write_bytes(raw)
                    rgb=list(Image.open(BytesIO(raw)).convert('RGB').getdata());magenta=sum(r>235 and b>235 and g<25 for r,g,b in rgb);cyan=sum(r<25 and 170<g<240 and b>235 for r,g,b in rgb)
                    if leaf=='park':assert magenta==0 and cyan==0,(leaf,magenta,cyan)
                    else:assert cyan>1000 and magenta==0,(leaf,magenta,cyan)
                assert sql_count()==before+1
                probe,query,count_sql=browser_probe(managed_root,base,'tegola-membership-live',rv,mid);actual_browser(base,query,count_sql,expect_membership=True)
                assert sql_count()==before+1
                print('TEGOLA_ACTUAL_MANAGED_MEMBERSHIP_RENDER_PASS 2 logical leaves / 1 physical MVT layer, native selected rows, MapLibre exact filter, warm SQL0',flush=True)
                # Deleting one of the merged logical memberships is a paint
                # revision, not a new physical dataset. Retained raw packets
                # stay private and current PNG/PBF both render only the bound leaf.
                tile_path=pp+'/tegola/tiles/14/5000/5000.pbf?'
                status,old_raw=call(base,'GET',tile_path+urlencode({'map':mid,'rev':rv}));assert status==200
                token=lambda leaf: next(v['filter'][1] for v in layers if v['id']==leaf+':fill').strip('|')
                retained,removed=token('forest'),token('park')
                physical=layers[0]['source-layer'];old_features=subset_wire(old_raw)[physical][2]
                expected=[row[0] for row in old_features if retained in row[1].strip('|').split('|')]
                assert expected and any(removed in row[1].strip('|').split('|') for row in old_features)
                managed_draft['nodes']=[managed_draft['nodes'][0]]
                after_delete=js(base,'PUT',pp,managed_draft)['revision']
                selected=js(base,'GET',pp+'/tegola/status')
                assert selected['available'] and selected['style_revision']==after_delete and selected['map']==mid and not selected['maplibre_unsupported'],selected
                status,raw=call(base,'POST',pp+'/composite/18/80004/80008.png',{'layers':[{'id':'forest'}],'renderer':'cpu','recover_sources':True})
                assert status==200 and Image.open(BytesIO(raw)).convert('RGBA').tobytes()==Image.open(OUT/'positive-member-forest.png').convert('RGBA').tobytes()
                q=urlencode({'map':mid,'rev':after_delete})
                status,raw=call(base,'GET',tile_path+q);assert status==200,(status,raw[:200])
                decoded=subset_wire(raw);assert set(decoded)=={physical}
                keys,values,features=decoded[physical]
                assert [row[0] for row in features]==expected
                assert all(row[1]=='|'+retained+'|' for row in features)
                assert all(removed.encode() not in v for v in values),'deleted token leaked in MVT dictionary'
                assert keys==['__rms_members'] and len(values)==1,(keys,values)
                assert call(base,'GET',tile_path+urlencode({'map':mid,'rev':rv}))[0]==409
                new_style=js(base,'GET',pp+'/tegola/style.json?'+q);assert 'park:fill' not in [l['id'] for l in new_style['layers']]
                probe,query,count_sql=browser_probe(managed_root,base,'tegola-membership-live',after_delete,mid)
                with sync_playwright() as pw:
                    browser=pw.chromium.launch(executable_path=shutil.which('google-chrome') or shutil.which('chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader'])
                    page=browser.new_page(viewport={'width':180,'height':180});page.goto(base+'/studio')
                    page.wait_for_function('window.bridge?.ready',timeout=120000);assert page.evaluate('window.bridge.errors')==[]
                    image=page.locator('#map').screenshot(timeout=120000);(OUT/'managed-delete-pbf.png').write_bytes(image)
                    rgb=list(Image.open(BytesIO(image)).convert('RGB').getdata())
                    assert sum(r<25 and 170<g<240 and b>235 for r,g,b in rgb)>10000
                    assert not any(r>235 and b>235 and g<25 for r,g,b in rgb);browser.close()
                assert sql_count()==before+1,'deleted membership caused SQL rebuild'
                print('TEGOLA_MANAGED_DELETE_REBIND_PASS retained cache, native PNG and PBF exact retained geometry, compact dictionary and browser, no SQL, deleted membership not exported',flush=True)
                # The same retained managed standard subset must be exportable
                # by default; no manual omission flag or SQL rebuild. Compare
                # scope-local PNG against a separate native archive-only app.
                expected_pbf=raw
                code,expected_png=call(base,'GET',pp+'/tiles/forest/14/5000/5000.png?renderer=cpu');assert code==200
                archive_request={'revision':after_delete,'bounds':[tile_lon(5000.25),tile_lat(5000.75),tile_lon(5000.75),tile_lat(5000.25)],'minzoom':14,'maxzoom':14,'max_bytes':64*1024**2}
                export_endpoint=pp+'/mbtiles/export'
                plan=js(base,'POST',export_endpoint+'/plan',archive_request)
                assert plan['total']==1 and plan['profile']['omitted_layers']==[],plan
                actual_layers=plan['profile']['vector_layers']
                assert len(actual_layers)==1 and actual_layers[0]['id']==physical and actual_layers[0]['fields']=={'__rms_members':'String'}
                job=js(base,'POST',export_endpoint,archive_request)
                for _ in range(150):
                    exported=js(base,'GET',export_endpoint)
                    if exported['state'] not in ('running','publishing'):break
                    time.sleep(.2)
                assert exported['state']=='complete' and exported['done']==exported['total']==1,exported
                archive=root/'projects'/'.mbtiles-exports'/'tegola-membership-live'/job['id']/'map.mbtiles'
                with sqlite3.connect(archive.as_uri()+'?mode=ro',uri=True) as db:
                    metadata=dict(db.execute('SELECT name,value FROM metadata'))
                    assert json.loads(metadata['json'])['vector_layers']==actual_layers
                    assert metadata['rustmap_style_revision']==after_delete and metadata['rustmap_native_lossless']=='false'
                    row=db.execute('SELECT zoom_level,tile_column,tile_row,tile_data FROM tiles').fetchone()
                    assert row[:3]==(14,5000,2**14-1-5000) and row[3]==expected_pbf
                    assert all(removed.encode() not in v for v in subset_wire(row[3])[physical][1])
                    assert db.execute('PRAGMA quick_check').fetchall()==[('ok',)]
                assert sql_count()==before+1
                archive_port=port();archive_base=f'http://127.0.0.1:{archive_port}'
                archive_config=managed_root/'subset-archive.json';archive_config.write_text(json.dumps({'renderer':'cpu','layers':[{'id':'archived','title':'Retained forest','kind':'vector','path':str(archive),
                    'vector_mbtiles':{'layer':physical,'fields':['__rms_members']},'min_zoom':14,'max_zoom':14,'style':managed_draft['nodes'][0]['style']}]}))
                archive_env={k:v for k,v in env2.items() if not k.startswith(('MAP_TEGOLA_','MAP_POSTGIS_')) and k not in ('MAP_TILE_TEST_POSTGIS_DSN','MAP_REGION_DSN','MAP_PROJECTS_DIR','MAP_DISK_TILE_CACHE_DIR')}
                archive_env.update(MAP_CONFIG=str(archive_config),MAP_BIND=f'127.0.0.1:{archive_port}',MAP_TILEJSON_ORIGIN=archive_base,MAP_DISK_TILE_CACHE_MODE='off')
                with process(SERVER,[],archive_env,managed_root/'subset-archive.log','subset-archive',health=archive_base+'/healthz'):
                    code,archived_png=call(archive_base,'GET','/tiles/archived/14/5000/5000.png?renderer=cpu');assert code==200
                    assert Image.open(BytesIO(archived_png)).convert('RGBA').tobytes()==Image.open(BytesIO(expected_png)).convert('RGBA').tobytes()
                assert sql_count()==before+1,'retained archive or independent native reader performed SQL'
                print('TEGOLA_MBTILES_RETAINED_SUBSET_PASS default plan, current fields and members, exact PBF, independent DB-free native PNG, warm SQL0',flush=True)

        print('TEGOLA_ACTUAL_MANAGED_ACTIVATION_PASS actual probe before pointer, shared live PNG/PBF/browser, managed worker cleanup and offline restart',flush=True)
if __name__=='__main__':run()
