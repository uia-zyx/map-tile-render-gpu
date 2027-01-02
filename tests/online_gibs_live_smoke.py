"""Real NASA WMS catalog and uneven regional viewport through native project API.
Only fixed public sources, no user data, no mutable date assumptions or arbitrary URLs.
Usage: python3 tests/online_gibs_live_smoke.py BIN
"""
import contextlib, hashlib, io, json, os, pathlib, socket, subprocess, sys, tempfile, time
from urllib.request import Request, urlopen
from urllib.error import HTTPError
from PIL import Image
BIN=pathlib.Path(sys.argv[1]).resolve()
PROJECT='/api/projects/gibs-fixture';ROOT=PROJECT+'/assets/online'
BBOX=[5285576.603888092,5306922.933928509,5291500.473580194,5311700.248196333]
def call(base,path,data=None,method=None):
    req=Request(base+path,method=method,data=None if data is None else json.dumps(data).encode(),headers={'Content-Type':'application/json'})
    try:r=urlopen(req,timeout=65)
    except HTTPError as e:r=e
    with r:return r.status,r.read()
def ok(base,path,data=None,method=None):
    status,raw=call(base,path,data,method);assert status==200,(path,status,raw[:200]);return json.loads(raw)
def download(base,source,date):
    job=ok(base,ROOT,{'dataset_id':source,'regional':{'date':date,'bbox':BBOX}},'POST')
    deadline=time.monotonic()+120
    while time.monotonic()<deadline and job['state'] in ('running','publishing'):
        time.sleep(.5);job=ok(base,ROOT+'/'+job['id'])
    return job
with tempfile.TemporaryDirectory() as directory:
    root=pathlib.Path(directory);(root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[],'view':{'lat':42.98252,'lon':47.50775,'zoom':14}}))
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k in ('MAP_NASA_HTTPS_PROXY','MAP_NASA_CA_BUNDLE')}
    env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_ONLINE_DATA_RESERVE_MIB='128',MAP_DISK_TILE_CACHE_MODE='off',MAP_AI_ENABLE='0')
    with (root/'server.log').open('wb') as log:
        p=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for i in range(500):
                assert p.poll() is None
                try:
                    if ok(base,'/healthz')['status']=='ok':break
                except OSError:pass
                time.sleep(.1)
            else:raise AssertionError('not ready')
            revision=ok(base,PROJECT,{'title':'GIBS fixture','clone_configured':False},'POST')['revision']
            dates=ok(base,ROOT+'/imagery-dates')['sources'];assert dates and all(s['dates'][0]==s['latest'] for s in dates),dates
            assert dates[0]['latest']==max(s['latest'] for s in dates),dates
            assert all(len(s['dates'])<=60 and sorted(s['dates'],reverse=True)==s['dates'] for s in dates)
            assert all(s['dataset']['id'] in ('nasa-gibs-modis-terra','nasa-gibs-modis-aqua','nasa-gibs-viirs-noaa20','nasa-gibs-viirs-noaa21') for s in dates)
            latest=download(base,dates[0]['dataset']['id'],dates[0]['latest'])
            assert latest['state']=='complete' or (latest['state']=='failed' and latest['error_code']=='imagery_empty'),latest
            # Known historical sunny sample; unlike a mutable latest selection it is reproducible.
            aqua=next(s for s in dates if s['dataset']['id']=='nasa-gibs-modis-aqua');assert any(r['start']<='2025-08-01'<=r['end'] for r in aqua['ranges'])
            job=download(base,aqua['dataset']['id'],'2025-08-01');assert job['state']=='complete',job
            result=job['result'];assert result['regional']['bbox']==BBOX and result['dataset']['id']==aqua['dataset']['id'];asset=result['receipt']['asset'];assert asset['path'].startswith('images/uploads/nasa-gibs-modis-aqua-2025-08-01-'),asset
            assert asset['metadata']['width']>0 and asset['metadata']['height']>0
            assert ok(base,PROJECT)['revision']==revision
            stale=download(base,aqua['dataset']['id'],'2099-01-01');assert stale['state']=='failed' and stale['error_code']=='imagery_date_unavailable',stale
            print('NASA_GIBS_NATIVE_PASS',json.dumps({'latest':dates[0]['latest'],'source':dates[0]['dataset']['id'],'latest_state':latest['state'],'historical_asset':asset,'invalid_date':stale['error_code']},ensure_ascii=False),flush=True)
        except BaseException:
            print((root/'server.log').read_text()[-9000:],file=sys.stderr);raise
        finally:p.terminate();p.wait(timeout=15)
