#!/usr/bin/env python3
"""Real Tegola v0.21.2 + read-only PostGIS + MapLibre, no mock source."""
import contextlib, copy, gzip, importlib.util, io, json, os, pathlib, shutil, socket, statistics, subprocess, sys, tempfile, time, tomllib
from urllib.request import Request,urlopen
from PIL import Image
from playwright.sync_api import sync_playwright
from aggregate_mvt_http_smoke import ns
ROOT=pathlib.Path(__file__).resolve().parents[1]
SCRIPT=ROOT/'tools/export_tegola.py'
BIN=pathlib.Path(sys.argv[1]).resolve();CONTAINER=sys.argv[2];OUT=pathlib.Path(sys.argv[3]).resolve();OUT.mkdir(parents=True,exist_ok=True)
Z,X,Y=14,5000,5000
def port():
    with socket.socket() as s:s.bind(('127.0.0.1',0));return s.getsockname()[1]
def query(sql):
    return subprocess.check_output(['docker','exec',CONTAINER,'psql','-XAt','-U','postgres','-d','map_test','-c',sql],text=True).strip()
def count():
    return int(query("SELECT coalesce(sum(calls),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query ILIKE '%ST_AsMVT%'"))
def get(url):
    t=time.monotonic()
    with urlopen(Request(url,headers={'Accept-Encoding':'gzip'}),timeout=15) as r:
        raw=r.read();raw=gzip.decompress(raw) if raw[:2]==b'\x1f\x8b' else raw
        return raw,(time.monotonic()-t)*1000
def layer_name(id):return 'l_'+id.encode().hex()
def inspect(raw):
    result={}
    for f,w,layer in ns['proto'](raw,128):
        assert f==3 and w==2
        fields=list(ns['proto'](layer));name=next(v.decode() for k,t,v in fields if k==1)
        assert not any(k in (3,4) for k,t,v in fields),'unapproved attributes'
        rows=[v for k,t,v in fields if k==2]
        assert all(not any(k==1 for k,t,v in ns['proto'](row)) for row in rows),'unexpected feature identity'
        result[name]=len(rows)
    return result
def wait_http(base,proc):
    for _ in range(120):
        if proc.poll() is not None:raise AssertionError(f'process exited {proc.returncode}')
        try:
            with urlopen(base,timeout=2) as r: return
        except OSError:time.sleep(.15)
    raise AssertionError('startup timeout')
def screen(page,name,color):
    raw=page.locator('#map').screenshot(timeout=120000);(OUT/(name+'.png')).write_bytes(raw)
    im=Image.open(io.BytesIO(raw)).convert('RGB');px=list(im.getdata())
    selected=sum((r>235 and b>235 and g<25) if color=='magenta' else (g>235 and r<25 and b<25) for r,g,b in px)
    assert selected>100,(name,selected);return selected
def run():
    rgba0=[0,0,0,0]
    base_layer={'schema':'map_tile_test','table':'tegola_geometry','geometry':'geom','srid':3857,'filters':[{'column':'active','op':'eq','value':True}]}
    spec={'project':'fixture','source_id':'readonly','data_revision':'generation-1','layers':[dict(base_layer,id='park',geometry_type='Polygon',table='tegola_polygons',style={'fill':[1,0,1,1],'stroke':rgba0,'point':rgba0,'width':0,'radius':0}),dict(base_layer,id='poi',geometry_type='Point',table='tegola_points',style={'fill':rgba0,'stroke':rgba0,'point':[1,1,0,1],'width':0,'radius':5})]}
    with tempfile.TemporaryDirectory() as d:
        root=pathlib.Path(d);tp=port();vp=port();base=f'http://127.0.0.1:{tp}';webbase=f'http://127.0.0.1:{vp}'
        manifest=root/'manifest.json';manifest.write_text(json.dumps(spec))
        # Test actual CLI entry point, portable credential placeholders, stable source key.
        subprocess.run([sys.executable,str(SCRIPT),str(manifest),str(root/'export'),'--base-url',base,'--port',str(tp),'--cache-maxzoom','14'],check=True)
        config=root/'export/tegola.toml';style_path=root/'export/style.json';st=json.loads(style_path.read_text());data=json.loads((root/'export/export.json').read_text())
        config_text=config.read_text();assert '${TEGOLA_PG_URI}' in config_text and 'password=' not in config_text
        parsed=tomllib.loads(config_text);assert parsed['cache']['max_zoom']==14 and parsed['providers'][0]['layers'][0]['id_fieldname']==''
        # Source identity does not depend on paint, but changes for data revision.
        mod=importlib.util.spec_from_file_location('rms_exporter',SCRIPT);module=importlib.util.module_from_spec(mod);mod.loader.exec_module(module)
        changed=copy.deepcopy(spec);changed['layers'][0]['style']['fill']=[0,1,0,1];assert module.export(changed,base)[2]['map']==data['map']
        changed['data_revision']='generation-2';assert module.export(changed,base)[2]['map']!=data['map']
        for invalid in [dict(spec,source_id='../../bad'),dict(spec,layers=[{**spec['layers'][0],'style':{**spec['layers'][0]['style'],'label':{'field':'secret'}}}]),dict(spec,layers=[{**spec['layers'][0],'schema':'bad;drop'}])]:
            try:module.export(invalid,base);raise AssertionError('unsupported descriptor accepted')
            except ValueError:pass
        env={k:v for k,v in os.environ.items() if not k.startswith('PG')};env.update(TEGOLA_PG_URI=os.environ['TEGOLA_TEST_PG_URI'],TEGOLA_CACHE_PATH=str(root/'cache'))
        with (OUT/'tegola.log').open('wb') as log:
            proc=subprocess.Popen([str(BIN),'serve','--config='+str(config)],env=env,stdout=log,stderr=log)
            try:
                wait_http(base,proc);url=st['sources']['map-data']['tiles'][0].format(z=Z,x=X,y=Y)
                before=count();cold,cold_ms=get(url);mid=count();assert mid-before==1,(before,mid)
                assert inspect(cold)=={layer_name('park'):1,layer_name('poi'):1},inspect(cold)
                assert b'never expose' not in cold
                timings=[]
                for _ in range(10):
                    warm,ms=get(url);assert warm==cold;timings.append(ms)
                assert count()==mid and any(p.is_file() for p in (root/'cache').rglob('*')),'native disk cache miss'
                print('TEGOLA_ACTUAL_CACHE_PASS',len(cold),'cold_ms',round(cold_ms,2),'warm_median_ms',round(statistics.median(timings),2),'warm_sql_delta',count()-mid,flush=True)
                (OUT/'real.pbf').write_bytes(cold);(OUT/'tegola.toml').write_text(config_text);(OUT/'style.json').write_text(style_path.read_text())
                # Browser uses exact generated style and authentic upstream MapLibre package.
                center=json.loads(query(f"SELECT ST_AsGeoJSON(ST_Transform(ST_Centroid(ST_TileEnvelope({Z},{X},{Y})),4326))"))['coordinates']
                web=ROOT/'web';probe=web/'tegola-probe.html';script=web/'src/tegola-probe.ts'
                assert not probe.exists() and not script.exists()
                probe.write_text('<!doctype html><meta charset="utf-8"><style>html,body,#map{width:400px;height:320px;margin:0}</style><div id="map"></div><script type="module" src="/src/tegola-probe.ts"></script>')
                script.write_text("import {Map,setWorkerUrl} from 'maplibre-gl';import 'maplibre-gl/dist/maplibre-gl.css';import worker from 'maplibre-gl/dist/maplibre-gl-worker.mjs?url';setWorkerUrl(worker);const map=new Map({container:'map',style:"+json.dumps(st)+",center:"+json.dumps(center)+",zoom:14,maxZoom:22,fadeDuration:0,renderWorldCopies:false,attributionControl:false});window.bridge={map,ready:false,error:null};map.on('error',e=>window.bridge.error=e.error?.message);map.on('idle',()=>window.bridge.ready=true);")
                with (OUT/'vite.log').open('wb') as vlog:
                    vite=subprocess.Popen([str(web/'node_modules/.bin/vite'),'--host','127.0.0.1','--port',str(vp),'--strictPort'],cwd=web,stdout=vlog,stderr=vlog)
                    try:
                        wait_http(webbase+'/tegola-probe.html',vite)
                        with sync_playwright() as pw:
                            browser=pw.chromium.launch(executable_path=shutil.which('google-chrome') or shutil.which('chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader'])
                            page=browser.new_page(viewport={'width':400,'height':320});reqs=[];page.on('request',lambda r:reqs.append(r.url));page.goto(webbase+'/tegola-probe.html')
                            page.wait_for_function('window.bridge?.ready||window.bridge?.error',timeout=120000);assert page.evaluate('window.bridge.error') is None,page.evaluate('window.bridge.error')
                            counts=[screen(page,'z14','magenta')]
                            for z in (18,22):
                                page.evaluate('(z)=>{window.bridge.ready=false;window.bridge.map.jumpTo({zoom:z})}',z)
                                page.wait_for_function('window.bridge.ready||window.bridge.error',timeout=120000);assert page.evaluate('window.bridge.error') is None,page.evaluate('window.bridge.error')
                                counts.append(screen(page,f'z{z}','magenta'))
                            vector=[u for u in reqs if '/maps/' in u and '.pbf' in u];assert vector and all('/14/' in u for u in vector),vector
                            assert count()==mid,'browser overzoom caused source query'
                            before=len(reqs);page.evaluate("()=>{window.bridge.ready=false;window.bridge.map.setPaintProperty('park:fill','fill-color','#00ff00')}")
                            page.wait_for_function('window.bridge.ready||window.bridge.error',timeout=120000);assert screen(page,'recolor','green')>100 and not any('.pbf' in u for u in reqs[before:]) and count()==mid
                            print('TEGOLA_ACTUAL_MAPLIBRE_PASS',counts,'PBF_requests',len(vector),'overzoom_levels_18_22','source_sql_delta',count()-mid,flush=True);browser.close()
                    finally:vite.terminate();vite.wait(timeout=15);probe.unlink();script.unlink()
            finally:proc.terminate();proc.wait(timeout=15)
if __name__=='__main__':run()
