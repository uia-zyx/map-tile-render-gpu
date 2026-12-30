"""Independent actual registered PostGIS geometry/typed SQL-WHERE UI gate."""
import json, os, pathlib, socket, subprocess, sys, tempfile, time
from urllib.request import Request, urlopen

ROOT = pathlib.Path(__file__).resolve().parents[1]
BIN = pathlib.Path(sys.argv[1]).resolve()
OUT = pathlib.Path(sys.argv[2]).resolve()

def call(base, path, method='GET', data=None, revision=None):
    req = Request(base + path, method=method,
        data=json.dumps(data).encode() if data is not None else None,
        headers={'Content-Type':'application/json', **({'If-Match':'"'+revision+'"'} if revision else {})})
    with urlopen(req, timeout=30) as resp:
        return json.load(resp)

with tempfile.TemporaryDirectory() as dirname:
    root = pathlib.Path(dirname)
    (root/'projects').mkdir()
    (root/'base.geojson').write_text('{"type":"FeatureCollection","features":[]}')
    config = {'renderer':'cpu','view':{'lon':0,'lat':0,'zoom':0},
      'layers':[{'id':'base','title':'Base','kind':'geojson','path':'base.geojson','style':{'point':[1,0,0,1],'radius':5}}],
      'catalog':{'sources':[{'id':'fixture','title':'Read-only fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN',
        'tables':[{'id':'query_group','schema':'map_tile_test','table':'query_group','geometry_column':'geom'}]}],'trees':[]}}
    (root/'config.json').write_text(json.dumps(config))
    with socket.socket() as sock:
        sock.bind(('127.0.0.1',0))
        port=sock.getsockname()[1]
    base=f'http://127.0.0.1:{port}'
    env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
    env.update(MAP_CONFIG=str(root/'config.json'),MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',
      MAP_PROJECTS_DIR=str(root/'projects'),MAP_WEB_DIST=str(ROOT/'web/dist'),MAP_AI_ENABLE='0',
      MAP_DISK_TILE_CACHE_MODE='off',MAP_MANUAL_SQL='1')
    OUT.mkdir(parents=True,exist_ok=True)
    with (root/'server.log').open('wb') as log:
        proc=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(240):
                assert proc.poll() is None, 'fixture server exited'
                try:
                    if call(base,'/healthz')['status']=='ok': break
                except OSError: pass
                time.sleep(.15)
            else: raise AssertionError('fixture readiness timeout')
            path='/api/projects/query-browser'
            created=call(base,path,'POST',{'title':'Query group browser','clone_configured':False})
            call(base,path,'PUT',{'title':'Query group browser','sources':[{'kind':'catalog','id':'source',
              'source_id':'fixture','table_id':'query_group'}],'nodes':[],'view':{'lon':0,'lat':0,'zoom':0}},
              created['revision'])
            subprocess.run(['node',str(ROOT/'tests/query_group_browser_smoke.mjs'),base,str(OUT)],
              cwd=ROOT,check=True,timeout=140)
            print('STUDIO_SQL_SOURCE_ACTUAL_BROWSER_PASS real registered source metadata, read-only SQL-WHERE, delayed request and stale input fence')
        finally:
            proc.terminate()
            try: proc.wait(timeout=15)
            except subprocess.TimeoutExpired: proc.kill();proc.wait()
            # Preserve a redacted diagnostic on every exit.
            text=(root/'server.log').read_text(errors='replace').replace(env['MAP_TILE_TEST_POSTGIS_DSN'],'<redacted>')
            (OUT/'studio-sql-source.log').write_text(text)
