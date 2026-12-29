#!/usr/bin/env python3
"""Independent unquantized PostGIS fidelity diagnostic, not a migration gate PASS.
Tegola cap14 and finer cap22 use the same persistent cache/strict Rust path.
Compare actual WebGL pixels against separate direct GeoJSON source; no MVT oracle.
"""
import contextlib, copy, hashlib, http.server, io, json, os, pathlib, shutil, subprocess, sys, tempfile, threading, time
from urllib.parse import urlsplit
from urllib.request import urlopen
from PIL import Image
from playwright.sync_api import sync_playwright
import tegola_shared_live as shared
ROOT, OUT = shared.ROOT, shared.OUT
TARGETS=[[22,1280255,1280128],[22,1280256,1280128]]
IDS=['thin','line','poi']
NAMES={k:'l_'+k.encode().hex() for k in IDS}
FIELDS={'feature_key':'String','name':'String','rank':'Number','active':'Boolean'}
COLORS={'tiny-006':'#ff00ff','tiny-023':'#ff8800','seam-solid':'#00ffff',
        'parallel-a':'#ff0000','parallel-b':'#0000ff','seam-line':'#00ff00','hidden-marker':'#ffff00'}
def sql_fixture():
    shared.query("""
CREATE TABLE map_tile_test.precision_polys(active boolean NOT NULL,feature_key text,name text,rank integer,geom geometry(Polygon,3857) NOT NULL);
CREATE TABLE map_tile_test.precision_lines(active boolean NOT NULL,feature_key text,name text,rank integer,geom geometry(LineString,3857) NOT NULL);
CREATE TABLE map_tile_test.precision_points(active boolean NOT NULL,feature_key text,name text,rank integer,geom geometry(Point,3857) NOT NULL);
CREATE TEMP TABLE precision_origin AS
SELECT ST_XMax(e) seam, (ST_XMax(e)-ST_XMin(e))/4096.0 step,
       ST_YMax(e) ymax FROM (SELECT ST_TileEnvelope(14,5000,5000)e)q;
ALTER TABLE precision_origin ADD COLUMN cx double precision,ADD COLUMN cy double precision;
UPDATE precision_origin SET cx=seam-(7+.25)*step,cy=ymax-(2055+.25)*step;
INSERT INTO map_tile_test.precision_polys
SELECT true,'tiny-006','tiny 0.06m',1,ST_MakeEnvelope(cx-.03,cy-.115,cx+.03,cy+.115,3857) FROM precision_origin
UNION ALL SELECT true,'tiny-023','tiny 0.23m',2,ST_MakeEnvelope(cx-2*step-.115,cy-.03,cx-2*step+.115,cy+.03,3857) FROM precision_origin
UNION ALL SELECT true,'seam-solid','seam solid',3,ST_MakeEnvelope(seam-1.6,cy-.30,seam+1.6,cy+.30,3857) FROM precision_origin;
INSERT INTO map_tile_test.precision_lines
SELECT true,'parallel-a','parallel a',1,ST_SetSRID(ST_MakeLine(ST_MakePoint(cx-2,cy),ST_MakePoint(cx+2,cy)),3857) FROM precision_origin
UNION ALL SELECT true,'parallel-b','parallel b',2,ST_SetSRID(ST_MakeLine(ST_MakePoint(cx-2,cy-.06),ST_MakePoint(cx+2,cy-.06)),3857) FROM precision_origin
UNION ALL SELECT true,'seam-line','SEAM',3,ST_SetSRID(ST_MakeLine(ST_MakePoint(seam-15,cy+1.5),ST_MakePoint(seam+15,cy+1.5)),3857) FROM precision_origin;
INSERT INTO map_tile_test.precision_points
SELECT true,'hidden-marker','HIDDEN',7,ST_SetSRID(ST_MakePoint(cx,cy+3),3857) FROM precision_origin;
CREATE INDEX ON map_tile_test.precision_polys USING gist(geom);
CREATE INDEX ON map_tile_test.precision_lines USING gist(geom);
CREATE INDEX ON map_tile_test.precision_points USING gist(geom);
GRANT SELECT(active,feature_key,name,rank,geom) ON map_tile_test.precision_polys,map_tile_test.precision_lines,map_tile_test.precision_points TO map_reader;
""")
    oracle={}
    tables=['precision_polys','precision_lines','precision_points']
    for lid,table in zip(IDS,tables):
        raw=shared.query(f"""SELECT json_build_object('type','FeatureCollection','features',json_agg(json_build_object(
'type','Feature','geometry',ST_AsGeoJSON(ST_Transform(geom,4326),15)::json,
'properties',json_build_object('feature_key',feature_key,'name',name,'rank',rank,'active',active)) ORDER BY rank)) FROM map_tile_test.{table}""")
        oracle[NAMES[lid]]=json.loads(raw)
    return {'targets':TARGETS,'layers':oracle}
def spec(cap):
    layers=[]
    for lid,table,geom in zip(IDS,['precision_polys','precision_lines','precision_points'],['Polygon','LineString','Point']):
        layers.append({'id':lid,'schema':'map_tile_test','table':table,'geometry':'geom','geometry_type':geom,'srid':3857,
                       'filters':[{'column':'active','op':'eq','value':True}],'fields':FIELDS,'visible':lid!='poi',
                       'style':{'fill':[1,0,1,1] if lid=='thin' else [0,0,0,0],
                                'stroke':[1,0,0,1] if lid=='line' else [0,0,0,0],
                                'point':[1,1,0,1] if lid=='poi' else [0,0,0,0],
                                'width':1 if lid=='line' else 0,'radius':4 if lid=='poi' else 0}})
    return {'project':'fidelity','source_id':'readonly','data_revision':f'precision-v1-cap{cap}','layers':layers}
def official(cache,meta,target):
    z,x,y=target; key=f"{meta['map']}/{z}/{x}/{y}"; file=cache/key
    marker=pathlib.Path(str(file)+'.rms-proof.json')
    if not file.exists() or not marker.exists():return None
    data=file.read_bytes();p=json.loads(marker.read_text())
    assert p=={'format':'rms-tegola-proof-v1','map':meta['map'],'key':key,'z':z,'x':x,'y':y,'bytes':len(data),
       'sha256':hashlib.sha256(data).hexdigest(),'validation_profile':'rust-native-mvt-v1'},p
    return data,p['sha256']
def style(exp,oracle,vector):
    st=json.loads((exp/'style.json').read_text())
    if not vector:
        st['sources']={n:{'type':'geojson','data':oracle['layers'][n],'maxzoom':22,'tolerance':0,'buffer':128} for n in NAMES.values()}
    for layer in st['layers']:
        if layer['type']=='background':layer['paint']['background-color']='#101010';continue
        n=layer['source-layer']
        if not vector:layer['source']=n;del layer['source-layer']
        t=layer['type']; keys={'fill':['tiny-006','tiny-023','seam-solid'],'line':['parallel-a','parallel-b','seam-line'],'circle':['hidden-marker']}[t]
        expr=['match',['get','feature_key']]
        for k in keys:expr.extend([k,COLORS[k]])
        expr.append('#cccccc')
        layer['paint'][t+'-color']=expr
        if t=='line':layer['paint']['line-width']=1.5
    # Name-bearing real symbol; local font uses browser-generated glyphs.
    # Measure labels separately from geometry; missing glyphs are a diagnostic failure.
    label={'id':'poi-label','type':'symbol','source':'map-data' if vector else NAMES['poi'],
           'layout':{'visibility':'none','text-field':['get','name'],'text-font':['Arial'],'text-size':13,'text-offset':[0,1.3],'text-allow-overlap':True},
           'paint':{'text-color':'#ffffff','text-halo-color':'#000000','text-halo-width':1}}
    if vector:label['source-layer']=NAMES['poi']
    st['layers'].append(label)
    # Separate actual dash/line-label mode on the same sealed source.
    line_source='map-data' if vector else NAMES['line']
    condition=['==',['get','feature_key'],'seam-line']
    dash={'id':'seam-dash','type':'line','source':line_source,'filter':condition,'layout':{'visibility':'none'},
          'paint':{'line-width':2,'line-color':'#ffffff','line-dasharray':[3,2]}}
    line_label={'id':'seam-label','type':'symbol','source':line_source,'filter':condition,
          'layout':{'visibility':'none','symbol-placement':'line','text-field':['get','name'],'text-font':['Arial'],'text-size':13,'text-allow-overlap':True},
          'paint':{'text-color':'#ffffff','text-halo-color':'#000000','text-halo-width':1}}
    if vector:
        dash['source-layer']=NAMES['line'];line_label['source-layer']=NAMES['line']
    st['layers'].extend([dash,line_label])
    return st
def mask(im,color):
    rgb=tuple(bytes.fromhex(color[1:]));return {i for i,p in enumerate(im.convert('RGB').getdata()) if all(abs(a-b)<=45 for a,b in zip(p,rgb))}
def browser(cache,exp,meta,oracle,base,out):
    served=[];expected={}
    cap=meta['cache_maxzoom']
    for index,(z,x,y) in enumerate(TARGETS):
        d=z-cap;target=(cap,x>>d,y>>d);official_bytes=official(cache,meta,target)
        if official_bytes is not None:
            native=(out/f'target-{index}-verified.pbf.gz').read_bytes()
            assert native==official_bytes[0],('native vs MapLibre source bytes differ',target)
            expected[target]=official_bytes[1]
    if len(expected)!=2:
        print('TEGOLA_FIDELITY_BROWSER_BLOCKED missing two independently validated actual anchors',cap,flush=True)
        return {'blocked':'native strict validation did not publish both anchors','expected_anchors':list(expected)}
    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            path=urlsplit(self.path).path.split('/')
            try:
                assert len(path)==6 and path[1]=='maps' and path[2]==meta['map']
                target=(int(path[3]),int(path[4]),int(path[5].removesuffix('.pbf')))
            except (ValueError,AssertionError):self.send_error(404);return
            tile=official(cache,meta,target)
            if tile is None:self.send_error(404);return
            raw,digest=tile;served.append((target,digest))
            self.send_response(200);self.send_header('Content-Type','application/vnd.mapbox-vector-tile');self.send_header('Content-Encoding','gzip');self.send_header('Content-Length',str(len(raw)));self.send_header('Access-Control-Allow-Origin','*');self.end_headers();self.wfile.write(raw)
        def log_message(self,*args):pass
    server=http.server.ThreadingHTTPServer(('127.0.0.1',urlsplit(base).port),Handler);threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
        # Camera centered on real east seam and child y midpoint; 900x400 covers both tiles at MapLibre z22.
        center=json.loads(shared.query("SELECT ST_AsGeoJSON(ST_Transform(ST_SetSRID(ST_MakePoint(ST_XMax(e),(ST_YMax(e)+ST_YMin(e))/2),3857),4326)) FROM (SELECT ST_TileEnvelope(22,1280255,1280128)e)q"))['coordinates']
        styles={'vector':style(exp,oracle,True),'reference':style(exp,oracle,False)}
        web=ROOT/'web';probe=web/'tegola-fidelity.html';script=web/'src/tegola-fidelity.ts';vp=shared.port()
        probe.write_text('<!doctype html><meta charset="utf-8"><style>html,body,#map{width:900px;height:400px;margin:0}</style><div id="map"></div><script type="module" src="/src/tegola-fidelity.ts"></script>')
        script.write_text("import {Map,setWorkerUrl} from 'maplibre-gl';import 'maplibre-gl/dist/maplibre-gl.css';import worker from 'maplibre-gl/dist/maplibre-gl-worker.mjs?url';setWorkerUrl(worker);"+
           "const styles="+json.dumps(styles)+";const mode=new URL(location.href).searchParams.get('mode');const map=new Map({container:'map',style:styles[mode],center:"+json.dumps(center)+",zoom:22,maxZoom:22,fadeDuration:0,renderWorldCopies:false,attributionControl:false});window.bridge={map,ready:false,errors:[]};map.on('error',e=>window.bridge.errors.push(e.error?.message));map.on('idle',()=>window.bridge.ready=true);")
        results={};images={};before=shared.count()
        with (out/'vite.log').open('wb') as log:
            vite=subprocess.Popen([str(web/'node_modules/.bin/vite'),'--host','127.0.0.1','--port',str(vp),'--strictPort'],cwd=web,stdout=log,stderr=log)
            try:
                url=f'http://127.0.0.1:{vp}/tegola-fidelity.html'
                for _ in range(100):
                    try:
                        with urlopen(url,timeout=2):break
                    except OSError:time.sleep(.15)
                else:raise AssertionError('vite startup')
                with sync_playwright() as pw:
                    b=pw.chromium.launch(executable_path=shutil.which('google-chrome') or shutil.which('chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader'])
                    for mode in ('vector','reference'):
                        page=b.new_page(viewport={'width':900,'height':400});urls=[];page.on('request',lambda r:urls.append(r.url));page.goto(url+'?mode='+mode)
                        page.wait_for_function('window.bridge?.ready',timeout=120000)
                        raw=page.locator('#map').screenshot(timeout=120000);(out/f'{mode}-geometry.png').write_bytes(raw);images[mode]=Image.open(io.BytesIO(raw)).copy()
                        observed=page.evaluate("()=>window.bridge.map.queryRenderedFeatures().filter(f=>f.properties?.feature_key).map(f=>({key:f.properties.feature_key,name:f.properties.name,rank:f.properties.rank,active:f.properties.active,type:f.geometry.type}))")
                        keys=sorted({f['key'] for f in observed})
                        pre=len(urls);page.evaluate("()=>{window.bridge.ready=false;window.bridge.map.setLayoutProperty('poi:circle','visibility','visible');window.bridge.map.setLayoutProperty('poi-label','visibility','visible')}")
                        page.wait_for_function('window.bridge.ready',timeout=120000)
                        hiddenraw=page.locator('#map').screenshot(timeout=120000);(out/f'{mode}-hidden-label.png').write_bytes(hiddenraw)
                        hidden=page.evaluate("()=>window.bridge.map.queryRenderedFeatures({layers:['poi:circle','poi-label']}).map(f=>({layer:f.layer.id,name:f.properties?.name,key:f.properties?.feature_key}))")
                        page.evaluate("()=>{window.bridge.ready=false;window.bridge.map.setLayoutProperty('seam-dash','visibility','visible');window.bridge.map.setLayoutProperty('seam-label','visibility','visible')}")
                        page.wait_for_function('window.bridge.ready',timeout=120000)
                        draw=page.locator('#map').screenshot(timeout=120000);(out/f'{mode}-dash-and-line-label.png').write_bytes(draw)
                        dash_label=page.evaluate("()=>window.bridge.map.queryRenderedFeatures({layers:['seam-dash','seam-label']}).map(f=>({layer:f.layer.id,name:f.properties?.name,key:f.properties?.feature_key}))")
                        pbf=[u for u in urls[pre:] if '.pbf' in u];assert not pbf,('hidden or dash/label refill',mode,pbf)
                        results[mode]={'rendered_feature_keys':keys,'rendered_typed_properties':observed,'hidden_and_label':hidden,'dash_and_line_label':dash_label,'errors':page.evaluate('window.bridge.errors'),'pbf_requests':len([u for u in urls if '.pbf' in u])}
                        page.close()
                    b.close()
            finally:vite.terminate();vite.wait(timeout=15);probe.unlink();script.unlink()
        assert served and all(expected.get(t)==d for t,d in served),('unexpected tile/digest',served,expected)
        assert set(t for t,d in served)==set(expected) and shared.count()==before
        fidelity={}
        for k,c in COLORS.items():
            if k=='hidden-marker':continue
            a,b=mask(images['vector'],c),mask(images['reference'],c)
            fidelity[k]={'vector_pixels':len(a),'unquantized_pixels':len(b),'pixel_iou':len(a&b)/len(a|b) if a|b else None}
        results.update({'per_feature_pixels':fidelity,'warm_sql_delta':shared.count()-before,
                        'served_verified_actual_xyz':[list(t) for t,d in served],'shared_digests':sorted(set(d for t,d in served))})
        print('TEGOLA_FIDELITY_BROWSER_DIAGNOSTIC',cap,json.dumps(results),flush=True)
        return results
    finally:server.shutdown();server.server_close()
def run():
    OUT.mkdir(exist_ok=True,parents=True);oracle=sql_fixture();oraclepath=OUT/'unquantized-oracle.json';oraclepath.write_text(json.dumps(oracle))
    final={}
    with tempfile.TemporaryDirectory() as td:
        root=pathlib.Path(td);cache=root/'cache';cache.mkdir(mode=0o700);ipc=root/'ipc';ipc.mkdir(mode=0o700)
        caps=tuple(map(int,os.environ.get('RUSTMAP_TEGOLA_FIDELITY_CAPS','14,22').split(',')))
        assert caps and all(x in (14,18,19,20,22) for x in caps)
        for cap in caps:
            out=OUT/f'precision-cap{cap}';out.mkdir();d=root/f'cap{cap}';d.mkdir()
            manifest=d/'manifest.json';manifest.write_text(json.dumps(spec(cap)));base=f'http://127.0.0.1:{shared.port()}';exp=d/'export'
            subprocess.run([sys.executable,str(ROOT/'tools/export_tegola.py'),str(manifest),str(exp),'--base-url',base,'--cache-maxzoom',str(cap)],check=True)
            meta=json.loads((exp/'export.json').read_text());before=shared.count()
            with shared.generator(ipc,exp,cache,f'precision{cap}') as sock:
                env=os.environ.copy();env.update(RUSTMAP_TEGOLA_IPC_MANIFEST=str(exp/'export.json'),RUSTMAP_TEGOLA_IPC_CACHE=str(cache),RUSTMAP_TEGOLA_IPC_SOCKET=str(sock),RUSTMAP_TEGOLA_IPC_OUTPUT=str(out),RUSTMAP_TEGOLA_FIDELITY_ORACLE=str(oraclepath))
                subprocess.run(['cargo','test','--locked','--test','tegola_ipc_rust','actual_tegola_unquantized_fidelity','--','--nocapture'],cwd=ROOT,env=env,check=True)
                cold=shared.count()-before
            warm_before=shared.count();env['RUSTMAP_TEGOLA_IPC_WARM_ONLY']='1';env['RUSTMAP_TEGOLA_IPC_OUTPUT']=str(out/'warm')
            subprocess.run(['cargo','test','--locked','--test','tegola_ipc_rust','actual_tegola_unquantized_fidelity','--','--nocapture'],cwd=ROOT,env=env,check=True)
            assert shared.count()==warm_before,'actual warm native query refilled source after helper stopped'
            final[str(cap)]={'cold_actual_sql':cold,'warm_native_sql':shared.count()-warm_before,'browser':browser(cache,exp,meta,oracle,base,out)}
    (OUT/'precision-diagnostic.json').write_text(json.dumps(final,indent=2))
    print('TEGOLA_PRECISION_DIAGNOSTIC_COMPLETE compare per-engine fidelity and actual SQL; NOT a lossless/default declaration',json.dumps(final),flush=True)
if __name__=='__main__':run()
