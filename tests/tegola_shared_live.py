#!/usr/bin/env python3
"""Actual native Go generation -> Rust validation/commit+PNG -> actual MapLibre.
No VM mock, no Tegola HTTP process, no Python validation commit.
"""
import contextlib, copy, gzip, hashlib, http.server, io, json, os, pathlib, shutil, socket, subprocess, sys, tempfile, threading, time
from urllib.parse import urlsplit
from urllib.request import urlopen
from PIL import Image
from playwright.sync_api import sync_playwright
ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(sys.argv[1]).resolve();CONTAINER=sys.argv[2];OUT=pathlib.Path(sys.argv[3]).resolve();OUT.mkdir(parents=True,exist_ok=True)
Z,X,Y=14,5000,5000
def query(sql):
    return subprocess.check_output(['docker','exec',CONTAINER,'psql','-XAt','-U','postgres','-d','map_test','-c',sql],text=True).strip()
def count():
    return int(query("SELECT coalesce(sum(calls),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query ILIKE '%ST_AsMVT%'"))
def port():
    with socket.socket() as s:s.bind(('127.0.0.1',0));return s.getsockname()[1]
def safe_log(raw,out):
    uri=os.environ['TEGOLA_TEST_PG_URI'];secret=urlsplit(uri).password
    text=raw.read_text(errors='replace').replace(uri,'<redacted-uri>')
    if secret:text=text.replace(secret,'<redacted>')
    out.write_text(text);print(text[-1200:],flush=True)
def wait_socket(proc,path):
    for _ in range(120):
        if proc.poll() is not None:raise AssertionError(f'generator exited {proc.returncode}')
        if path.exists():return
        time.sleep(.15)
    raise AssertionError('socket startup timeout')
def rpc(path,msg):
    import socket as s
    with s.socket(s.AF_UNIX) as conn:
        conn.settimeout(30);conn.connect(str(path));conn.sendall(json.dumps(msg).encode()+b'\n')
        line=conn.makefile('rb').readline(4097);assert len(line)<=4096
        return json.loads(line)
def export(root,spec,base):
    root.mkdir();manifest=root/'manifest.json';manifest.write_text(json.dumps(spec))
    subprocess.run([sys.executable,str(ROOT/'tools/export_tegola.py'),str(manifest),str(root/'export'),'--base-url',base],check=True)
    exp=root/'export';meta=json.loads((exp/'export.json').read_text())
    assert meta['format']=='rms-tegola-cache-v2' and meta['source_manifest']['validation_profile']=='rust-native-mvt-v1'
    assert os.environ['TEGOLA_TEST_PG_URI'] not in (exp/'tegola.toml').read_text()
    return exp,meta
@contextlib.contextmanager
def generator(root,exp,cache,name):
    socket_path=root/(name+'.sock');log_path=root/(name+'.log')
    env={k:v for k,v in os.environ.items() if not k.startswith('PG')};env.update(TEGOLA_PG_URI=os.environ['TEGOLA_TEST_PG_URI'],TEGOLA_CACHE_PATH=str(cache))
    with log_path.open('wb') as log:
        proc=subprocess.Popen([str(BIN),'--export',str(exp),'--socket',str(socket_path),'--workers','4'],env=env,stdout=log,stderr=log)
        try:
            wait_socket(proc,socket_path);yield socket_path
        finally:
            proc.terminate();proc.wait(timeout=20);safe_log(log_path,OUT/(name+'.log'))
def rust_test(exp,cache,sock,out,warm=False,reject=False):
    env=os.environ.copy();env.pop('RUSTMAP_TEGOLA_IPC_WARM_ONLY',None);env.pop('RUSTMAP_TEGOLA_IPC_REJECT',None);env.update(RUSTMAP_TEGOLA_IPC_MANIFEST=str(exp/'export.json'),RUSTMAP_TEGOLA_IPC_CACHE=str(cache),RUSTMAP_TEGOLA_IPC_SOCKET=str(sock),RUSTMAP_TEGOLA_IPC_OUTPUT=str(out))
    if warm:env['RUSTMAP_TEGOLA_IPC_WARM_ONLY']='1'
    if reject:env['RUSTMAP_TEGOLA_IPC_REJECT']='1'
    subprocess.run(['cargo','test','--locked','--test','tegola_ipc_rust','--','--nocapture'],cwd=ROOT,env=env,check=True)
def mixed_test(exp,cache,sock,out,n):
    out.mkdir(parents=True,exist_ok=True)
    env=os.environ.copy();env.update(RUSTMAP_TEGOLA_IPC_MANIFEST=str(exp/'export.json'),RUSTMAP_TEGOLA_IPC_CACHE=str(cache),RUSTMAP_TEGOLA_IPC_SOCKET=str(sock),RUSTMAP_TEGOLA_IPC_OUTPUT=str(out),RUSTMAP_TEGOLA_IPC_MIXED_CLIENTS=str(n))
    # A real PG lock, not injected delay or timing assertions on mocks.
    # Hold it until the Rust warm receipt exists and an actual cold session
    # is observed waiting for that lock. The old shared permit design can
    # starve warm reads at four concurrent cold requests.
    lock=subprocess.Popen(['docker','exec','-i',CONTAINER,'psql','-XAtq','-v','ON_ERROR_STOP=1','-U','postgres','-d','map_test'],stdin=subprocess.PIPE,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE,text=True)
    child=None
    before=count()
    try:
        lock.stdin.write("BEGIN; LOCK TABLE map_tile_test.tegola_polygons IN ACCESS EXCLUSIVE MODE;\n");lock.stdin.flush()
        for _ in range(80):
            if query("SELECT count(*) FROM pg_locks WHERE relation='map_tile_test.tegola_polygons'::regclass AND mode='AccessExclusiveLock' AND granted")=='1':break
            if lock.poll() is not None:raise AssertionError('fixture lock process failed')
            time.sleep(.05)
        else:raise AssertionError('fixture PostgreSQL lock not acquired')
        child=subprocess.Popen(['cargo','test','--locked','--test','tegola_ipc_rust','actual_tegola_mixed_cold_warm','--','--nocapture'],cwd=ROOT,env=env)
        deadline=time.monotonic()+15;blocked=False
        while time.monotonic()<deadline:
            blocked=blocked or int(query("SELECT count(*) FROM pg_stat_activity WHERE usename='map_reader' AND wait_event_type='Lock'"))>0
            if blocked and (out/'warm-done.json').is_file():break
            if child.poll() is not None:raise AssertionError(f'mixed Rust client exited before warm receipt: {child.returncode}')
            time.sleep(.1)
        else:raise AssertionError(('warm receipt missing while real cold query blocked',n,blocked))
        lock.stdin.write("COMMIT;\n\\q\n");lock.stdin.flush();lock.stdin.close()
        assert lock.wait(timeout=10)==0
        assert child.wait(timeout=100)==0
        after=count();assert after-before==n,(n,before,after)
        report=json.loads((out/'mixed.json').read_text());report.update(source_sql_delta=after-before,real_cold_query_blocked_while_warm=True)
        (out/'mixed.json').write_text(json.dumps(report,indent=2))
        print('TEGOLA_ACTUAL_MIXED_COUNTERS',json.dumps(report),flush=True)
    finally:
        if lock.poll() is None:
            try:lock.stdin.write("ROLLBACK;\n\\q\n");lock.stdin.flush();lock.stdin.close();lock.wait(timeout=10)
            except (OSError,ValueError,subprocess.TimeoutExpired):lock.terminate();lock.wait(timeout=10)
        if child is not None and child.poll() is None:child.terminate();child.wait(timeout=10)

def proof(cache,meta):
    key=f"{meta['map']}/{Z}/{X}/{Y}";file=cache/key;marker=pathlib.Path(str(file)+'.rms-proof.json')
    raw=file.read_bytes();p=json.loads(marker.read_text())
    assert p=={'format':'rms-tegola-proof-v1','map':meta['map'],'key':key,'z':Z,'x':X,'y':Y,'bytes':len(raw),'sha256':hashlib.sha256(raw).hexdigest(),'validation_profile':'rust-native-mvt-v1'},p
    return key,file,raw,p
def screen(page,name,color):
    raw=page.locator('#map').screenshot(timeout=120000);(OUT/(name+'.png')).write_bytes(raw)
    im=Image.open(io.BytesIO(raw)).convert('RGB');px=list(im.getdata())
    selected=sum((r>235 and b>235 and g<25) if color=='magenta' else (g>235 and r<25 and b<25) for r,g,b in px)
    assert selected>100,(name,selected);return selected
def browser(cache,exp,meta,base):
    # Test-only bridge serves the exact proof-verified cache file, does not call
    # Go/Pg/Tegola HTTP or substitute geometry. Native production route separate.
    key,file,raw,p=proof(cache,meta);served=[]
    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path!=f"/maps/{meta['map']}/{Z}/{X}/{Y}.pbf":self.send_error(404);return
            _,_,data,actual=proof(cache,meta);assert actual==p and data==raw
            served.append(hashlib.sha256(data).hexdigest());self.send_response(200);self.send_header('Content-Type','application/vnd.mapbox-vector-tile');self.send_header('Content-Encoding','gzip');self.send_header('Content-Length',str(len(data)));self.send_header('Access-Control-Allow-Origin','*');self.end_headers();self.wfile.write(data)
        def log_message(self,*args):pass
    server=http.server.ThreadingHTTPServer(('127.0.0.1',urlsplit(base).port),Handler);threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
        center=json.loads(query(f"SELECT ST_AsGeoJSON(ST_Transform(ST_Centroid(ST_TileEnvelope({Z},{X},{Y})),4326))"))['coordinates']
        st=json.loads((exp/'style.json').read_text());before=count();vp=port();web=ROOT/'web';probe=web/'tegola-probe.html';script=web/'src/tegola-probe.ts'
        assert not probe.exists() and not script.exists()
        probe.write_text('<!doctype html><meta charset="utf-8"><style>html,body,#map{width:320px;height:240px;margin:0}</style><div id="map"></div><script type="module" src="/src/tegola-probe.ts"></script>')
        script.write_text("import {Map,setWorkerUrl} from 'maplibre-gl';import 'maplibre-gl/dist/maplibre-gl.css';import worker from 'maplibre-gl/dist/maplibre-gl-worker.mjs?url';setWorkerUrl(worker);const map=new Map({container:'map',style:"+json.dumps(st)+",center:"+json.dumps(center)+",zoom:14,maxZoom:22,fadeDuration:0,renderWorldCopies:false,attributionControl:false});window.bridge={map,ready:false,error:null};map.on('error',e=>window.bridge.error=e.error?.message);map.on('idle',()=>window.bridge.ready=true);")
        with (OUT/'vite.log').open('wb') as log:
            vite=subprocess.Popen([str(web/'node_modules/.bin/vite'),'--host','127.0.0.1','--port',str(vp),'--strictPort'],cwd=web,stdout=log,stderr=log)
            try:
                url=f'http://127.0.0.1:{vp}/tegola-probe.html'
                for _ in range(100):
                    try:
                        with urlopen(url,timeout=2):break
                    except OSError:time.sleep(.15)
                else:raise AssertionError('vite startup')
                with sync_playwright() as pw:
                    b=pw.chromium.launch(executable_path=shutil.which('google-chrome') or shutil.which('chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader'])
                    page=b.new_page(viewport={'width':320,'height':240});urls=[];page.on('request',lambda r:urls.append(r.url));page.goto(url)
                    page.wait_for_function('window.bridge?.ready||window.bridge?.error',timeout=120000);assert page.evaluate('window.bridge.error') is None,page.evaluate('window.bridge.error')
                    pixels=[screen(page,'shared-z14','magenta')]
                    for z in (18,22):
                        page.evaluate('(z)=>{window.bridge.ready=false;window.bridge.map.jumpTo({zoom:z})}',z)
                        page.wait_for_function('window.bridge.ready||window.bridge.error',timeout=120000);assert page.evaluate('window.bridge.error') is None,page.evaluate('window.bridge.error')
                        pixels.append(screen(page,f'shared-z{z}','magenta'))
                    pre=len(urls);page.evaluate("()=>{window.bridge.ready=false;window.bridge.map.setPaintProperty('park:fill','fill-color','#00ff00')}")
                    page.wait_for_function('window.bridge.ready||window.bridge.error',timeout=120000);assert screen(page,'shared-recolor','green')>100 and not any('.pbf' in u for u in urls[pre:])
                    requests=[u for u in urls if '/maps/' in u and '.pbf' in u]
                    assert requests and all(u==f"{base}/maps/{meta['map']}/{Z}/{X}/{Y}.pbf" for u in requests),requests
                    assert served and set(served)=={p['sha256']} and count()==before
                    print('TEGOLA_REAL_SHARED_MAPLIBRE_PASS',pixels,'same_native_sha',p['sha256'],'actual_PBF_requests',len(requests),'source_sql_delta',count()-before,flush=True);b.close()
            finally:vite.terminate();vite.wait(timeout=15);probe.unlink();script.unlink()
    finally:server.shutdown();server.server_close()
def run():
    base_layer={'schema':'map_tile_test','table':'tegola_polygons','geometry':'geom','geometry_type':'Polygon','srid':3857,'filters':[{'column':'active','op':'eq','value':True}],'fields':{'name':'String','rank':'Number','active':'Boolean'},'style':{'fill':[1,0,1,1],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0}}
    spec={'project':'fixture','source_id':'readonly','data_revision':'generation-1','layers':[dict(base_layer,id='park'),dict(base_layer,id='poi',table='tegola_points',geometry_type='Point',style={'fill':[0,0,0,0],'stroke':[0,0,0,0],'point':[1,1,0,1],'width':0,'radius':5})]}
    with tempfile.TemporaryDirectory() as d:
        root=pathlib.Path(d);cache=root/'cache';cache.mkdir(mode=0o700);ipc=root/'ipc';ipc.mkdir(mode=0o700)
        base=f'http://127.0.0.1:{port()}';exp,meta=export(root/'generation1',spec,base)
        with generator(ipc,exp,cache,'first') as sock:
            before=count();rust_test(exp,cache,sock,OUT/'g1');after=count();assert after-before==1,(before,after)
            key,file,raw,p=proof(cache,meta);assert (OUT/'g1'/'validated.pbf.gz').read_bytes()==raw
            assert not rpc(sock,{'op':'prepare','z':23,'x':0,'y':0})['ok']
            assert count()==after
            for clients in (1,2,4,8,16):mixed_test(exp,cache,sock,OUT/'mixed'/str(clients),clients)
            after=count()
        # Warm native reads must require no helper or PostGIS query.
        rust_test(exp,cache,ipc/'first.sock',OUT/'g1',warm=True);assert count()==after
        browser(cache,exp,meta,base);assert count()==after
        # New immutable generation; old reader and proof remain valid.
        fresh=copy.deepcopy(spec);fresh['data_revision']='generation-2';exp2,meta2=export(root/'generation2',fresh,base)
        assert meta2['map']!=meta['map']
        with generator(ipc,exp2,cache,'second') as sock:
            before=count();rust_test(exp2,cache,sock,OUT/'g2');assert count()-before==1
            assert proof(cache,meta)[2]==raw and proof(cache,meta)[3]==p
        before=count();rust_test(exp,cache,ipc/'first.sock',OUT/'g1',warm=True);assert count()==before
        print('TEGOLA_GENERATION_SWITCH_PASS old committed bytes retained, new generation distinct',meta['map'],meta2['map'],flush=True)
        dense=copy.deepcopy(spec);dense['data_revision']='generation-dense';dense['layers']=[dict(spec['layers'][1],table='tegola_dense')]
        exp3,meta3=export(root/'generation-dense',dense,base)
        with generator(ipc,exp3,cache,'dense') as sock:
            rust_test(exp3,cache,sock,OUT/'dense',reject=True)
            file=cache/meta3['map']/str(Z)/str(X)/str(Y);assert not file.exists() and not pathlib.Path(str(file)+'.rms-proof.json').exists()
            print('TEGOLA_REAL_DENSE_REJECT_PASS Rust refused over-budget geometry without publishing cache/proof',flush=True)
if __name__=='__main__':run()
