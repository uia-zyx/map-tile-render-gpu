#!/usr/bin/env python3
"""Real persistent native Go Tegola IPC; actual PostGIS read-only and cache."""
import concurrent.futures, gzip, hashlib, importlib.util, json, os, pathlib, socket, subprocess, sys, tempfile, time
from aggregate_mvt_http_smoke import ns
from urllib.parse import urlsplit
ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(sys.argv[1]).resolve();CONTAINER=sys.argv[2];OUT=pathlib.Path(sys.argv[3]).resolve();OUT.mkdir(parents=True,exist_ok=True)
Z,X,Y=14,5000,5000
def count():
    sql="SELECT coalesce(sum(calls),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query ILIKE '%ST_AsMVT%'"
    return int(subprocess.check_output(['docker','exec',CONTAINER,'psql','-XAt','-U','postgres','-d','map_test','-c',sql],text=True).strip())
def rpc(path,msg):
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(30);s.connect(str(path));s.sendall(json.dumps(msg).encode()+b'\n')
        line=s.makefile('rb').readline(4097);assert len(line)<=4096
        return json.loads(line)
def wait_socket(proc,path):
    for _ in range(120):
        if proc.poll() is not None:raise AssertionError(f'generator exited {proc.returncode}')
        if path.exists():return
        time.sleep(.15)
    raise AssertionError('socket startup timeout')
def inspect(raw):
    result={}
    for f,w,layer in ns['proto'](gzip.decompress(raw),128):
        assert f==3 and w==2
        fields=list(ns['proto'](layer));name=next(v.decode() for k,t,v in fields if k==1)
        rows=[v for k,t,v in fields if k==2];keys=[v.decode() for k,t,v in fields if k==3]
        assert all(not any(k==1 for k,t,v in ns['proto'](row)) for row in rows),'unexpected feature IDs'
        result[name]=(len(rows),set(keys))
    return result
def safe_log(path):
    uri=os.environ['TEGOLA_TEST_PG_URI'];secret=urlsplit(uri).password
    raw=path.read_text(errors='replace').replace(uri,'<redacted-uri>')
    if secret:raw=raw.replace(secret,'<redacted>')
    (OUT/'generator.log').write_text(raw)
    print(raw[-1000:],flush=True)
def run():
    base={'schema':'map_tile_test','table':'tegola_polygons','geometry':'geom','geometry_type':'Polygon','srid':3857,'filters':[{'column':'active','op':'eq','value':True}],'fields':{'name':'String','rank':'Number','active':'Boolean'},'style':{'fill':[1,0,1,1],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0}}
    spec={'project':'fixture','source_id':'readonly','data_revision':'generation-1','layers':[dict(base,id='park'),dict(base,id='poi',table='tegola_points',geometry_type='Point',style={'fill':[0,0,0,0],'stroke':[0,0,0,0],'point':[1,1,0,1],'width':0,'radius':5})]}
    with tempfile.TemporaryDirectory() as d:
        root=pathlib.Path(d);(root/'cache').mkdir(mode=0o700);(root/'ipc').mkdir(mode=0o700);(root/'manifest.json').write_text(json.dumps(spec))
        subprocess.run([sys.executable,str(ROOT/'tools/export_tegola.py'),str(root/'manifest.json'),str(root/'export'),'--base-url','http://127.0.0.1:8080'],check=True)
        meta=json.loads((root/'export/export.json').read_text());assert meta['format']=='rms-tegola-cache-v1'
        env={k:v for k,v in os.environ.items() if not k.startswith('PG')};env.update(TEGOLA_PG_URI=os.environ['TEGOLA_TEST_PG_URI'],TEGOLA_CACHE_PATH=str(root/'cache'))
        path=root/'ipc/gen.sock'
        cmd=[str(BIN),'--export',str(root/'export'),'--socket',str(path),'--workers','4']
        with (root/'generator.log').open('wb') as log:
            proc=subprocess.Popen(cmd,env=env,stdout=log,stderr=log)
            try:
                wait_socket(proc,path);before=count()
                # Eight simultaneous identical misses must share one actual source fetch.
                with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
                    results=list(pool.map(lambda _:rpc(path,{'z':Z,'x':X,'y':Y}),range(8)))
                assert all(r['ok'] for r in results),results
                assert sum(not r['hit'] for r in results)==1 and len({r['sha256'] for r in results})==1,results
                mid=count();assert mid-before==1,(before,mid)
                key=f"{meta['map']}/{Z}/{X}/{Y}";assert all(r['key']==key for r in results)
                f=root/'cache'/key;raw=f.read_bytes();assert hashlib.sha256(raw).hexdigest()==results[0]['sha256']
                names={('l_'+n.encode().hex()):(1,{'name','rank','active'}) for n in ('park','poi')}
                assert inspect(raw)==names,inspect(raw);payload=gzip.decompress(raw);assert b'never expose' not in payload
                for lid in ('park','poi'):
                    features=ns['decode'](payload,'l_'+lid.encode().hex(),{'name':'String','rank':'Number','active':'Boolean'},Z,X,Y)['features'];assert len(features)==1 and features[0]['properties']=={'name':lid,'rank':7,'active':True},features
                for z in (18,22):
                    r=rpc(path,{'z':z,'x':(X<<(z-Z))+1,'y':(Y<<(z-Z))+1});assert r['ok'] and r['hit'] and r['key']==key and r['sha256']==results[0]['sha256'],r
                assert count()==mid and f.read_bytes()==raw
                assert not rpc(path,{'z':23,'x':0,'y':0})['ok']
                assert not rpc(path,{'z':14,'x':X,'y':Y,'map':'../../bad'})['ok']
                assert count()==mid
                # A second generator for the same map must be refused even with another socket.
                other=subprocess.run([str(BIN),'--export',str(root/'export'),'--socket',str(root/'ipc/other.sock')],env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=12)
                assert other.returncode!=0 and b'writer' in other.stderr
                print('TEGOLA_NATIVE_IPC_PASS eight concurrent requests one SQL one cache write, z18/z22 actual parent',key,'bytes',len(raw),'sha256',results[0]['sha256'],flush=True)
                (OUT/'real.pbf.gz').write_bytes(raw);(OUT/'export.json').write_text(json.dumps(meta,indent=2))
            finally:proc.terminate();proc.wait(timeout=20);safe_log(root/'generator.log')
            # Same immutable cache survives process restart, no source SQL.
            proc=subprocess.Popen(cmd,env=env,stdout=log,stderr=log)
            try:
                wait_socket(proc,path);prior=count();again=rpc(path,{'z':Z,'x':X,'y':Y})
                assert again['ok'] and again['hit'] and count()==prior and hashlib.sha256(f.read_bytes()).hexdigest()==again['sha256']
                print('TEGOLA_NATIVE_IPC_RESTART_PASS persisted cache; zero SQL',flush=True)
            finally:proc.terminate();proc.wait(timeout=20)
if __name__=='__main__':run()
