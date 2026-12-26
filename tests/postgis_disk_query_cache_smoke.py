#!/usr/bin/env python3
"""Real PostGIS + persistent PNG: style-only reuse, actual age, restart and live policy."""
import contextlib, io, json, os, pathlib, socket, subprocess, sys, tempfile, time
from urllib.request import Request, urlopen
from urllib.error import HTTPError
from PIL import Image

BIN=pathlib.Path(sys.argv[1]).resolve()
DSN=os.environ['MAP_TILE_TEST_POSTGIS_DSN']
PATH='/api/projects/age'
TILE=PATH+'/composite/0/0/0.png'
URL=TILE+'?layers=a&renderer=cpu'
FRESH={'layers':[{'id':'a'}],'renderer':'cpu','recover_sources':True,'fresh':True}
TTL=8
RESTART_TTL=120  # CI renderer startup may exceed the short age-cap test window.

def call(b,p,method='GET',body=None):
    req=Request(b+p,method=method,headers={'Content-Type':'application/json'},
                data=json.dumps(body).encode() if body is not None else None)
    try:
        with urlopen(req,timeout=60) as out:return out.headers,out.read()
    except HTTPError as e:raise AssertionError((p,e.code,e.read()[:300])) from e

def obj(b,p,method='GET',body=None):return json.loads(call(b,p,method,body)[1])
def health(b):return obj(b,PATH+'/healthz')
def q(b):return health(b)['postgis_query_cache']
def disk(b):return health(b)['disk_tile_cache']
def paint(b,want='MISS',method='GET',body=None):
    h,png=call(b,URL if method=='GET' else TILE,method,body)
    assert h.get('X-Map-Cache')==want,(h,png[:40])
    return png

def color(png,expected):assert expected in Image.open(io.BytesIO(png)).convert('RGBA').getdata(),expected

def revise(b,draft,color=None,filter_id=None):
    if color is not None:draft['nodes'][0]['style']['point']=color
    if filter_id is not None:draft['nodes'][0]['filter']['value']=filter_id
    obj(b,PATH,'PUT',draft)

@contextlib.contextmanager
def renderer(root,reuse='1',diskmode='read-write',epoch='same',querymode='read-write',source_epoch='',ttl=TTL):
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    b=f'http://127.0.0.1:{port}'
    env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_TILE_TEST_POSTGIS_DSN=DSN,MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',
               MAP_AI_ENABLE='0',MAP_CONFIG=str(root/'config.json'),MAP_PROJECTS_DIR=str(root/'projects'),
               MAP_DISK_TILE_CACHE_MODE=diskmode,MAP_DISK_TILE_CACHE_EPOCH=epoch,
               MAP_DISK_TILE_CACHE_DIR=str(root/'projects'/'.tile-cache-v1'),
               MAP_DISK_TILE_CACHE_MAX_MIB='16',MAP_DISK_TILE_CACHE_TTL_SECS=str(ttl),
               MAP_POSTGIS_QUERY_CACHE_MODE=querymode,MAP_POSTGIS_QUERY_CACHE_TTL_SECS='30',
               MAP_POSTGIS_QUERY_CACHE_DISK_MISS_REUSE=reuse,MAP_POSTGIS_QUERY_CACHE_EPOCH=source_epoch)
    with (root/'renderer.log').open('a+') as log:
        proc=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(160):
                assert proc.poll() is None,'renderer exited'
                try:
                    if obj(b,'/healthz')['status']=='ok':break
                except OSError:pass
                time.sleep(.15)
            else:raise AssertionError('renderer readiness')
            yield b
        except Exception:
            log.seek(0); print(log.read()[-6000:]);raise
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()

with tempfile.TemporaryDirectory() as work:
    root=pathlib.Path(work);(root/'projects').mkdir()
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[],
        'catalog':{'sources':[{'id':'fixture','title':'Fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{
        'id':'places','schema':'map_tile_test','table':'places','geometry_column':'geom'}]}]}}))
    files=lambda:list((root/'projects'/'.tile-cache-v1').glob('*.bin'))
    draft={'title':'age policy','sources':[{'kind':'catalog','id':'source','source_id':'fixture','table_id':'places'}],
           'nodes':[{'kind':'layer','id':'a','title':'A','source_id':'source','filter':{'op':'eq','column':'id','value':'A'},
           'style':{'point':[1,0,0,1],'radius':6}}]}
    with renderer(root) as b:
        obj(b,PATH,'POST',{'title':'age','clone_configured':False});obj(b,PATH,'PUT',draft)
        assert q(b)['disk_miss_reuse'] is True
        red=paint(b);color(red,(255,0,0,255));assert q(b)['queries_completed']==1
        assert len(files())==1;first=files()[0].stat().st_mtime
        assert paint(b,'HIT')==red
        time.sleep(1.0)
        revise(b,draft,color=[1,1,0,1]);yellow=paint(b);color(yellow,(255,255,0,255));assert red!=yellow
        assert q(b)['queries_completed']==1 and q(b)['hits']==1,q(b)
        assert disk(b)['project_entries']==1,disk(b)
        assert len(files())==2,files()
        # Second file's managed age equals the first query lineage, not paint time.
        assert max(f.stat().st_mtime for f in files())<=first+.050,[f.stat().st_mtime for f in files()]
        assert paint(b,'HIT')==yellow
        time.sleep(max(0,first+TTL+.2-time.time()))
        before=disk(b)['writes'];assert paint(b)==yellow
        assert q(b)['queries_completed']==1 and q(b)['hits']==2,q(b)
        assert disk(b)['project_entries']==0 and disk(b)['writes']==before,disk(b)
        # Fresh bypasses RAM + PNG, writes a new actual age and resets lineage.
        assert paint(b,method='POST',body=FRESH)==yellow
        assert q(b)['queries_completed']==2 and q(b)['hits']==2,q(b)
        assert disk(b)['project_entries']==1
        # Query-affecting saved filter change must execute SQL (not merely re-paint).
        revise(b,draft,filter_id='C');empty=paint(b)
        assert not Image.open(io.BytesIO(empty)).convert('RGBA').getchannel('A').getbbox()
        assert q(b)['queries_completed']==3,q(b)
        # Return to A, different paint, anchored to explicit fresh query above.
        time.sleep(.8);revise(b,draft,color=[0,1,0,1],filter_id='A')
        green=paint(b);color(green,(0,255,0,255));assert q(b)['queries_completed']==3 and q(b)['hits']==3,q(b)
        assert disk(b)['project_entries']==1,disk(b)
        assert paint(b,'HIT')==green
    # Independent restart window: the 8s natural-expiry case above has already
    # proved the old query age is not renewed. A busy runner can take >8s simply
    # to start the renderer, so use a separate namespace and a sufficiently long
    # positive TTL for the persisted-HIT test. Test expiry deterministically
    # afterwards by aging only the known managed fixture file while stopped.
    with renderer(root,epoch='restart',ttl=RESTART_TTL) as b:
        revise(b,draft,color=[1,0,0,1]);before=set(files())
        red_again=paint(b);color(red_again,(255,0,0,255))
        assert q(b)['queries_completed']==1,q(b)
        fresh_files=set(files())-before;assert len(fresh_files)==1,fresh_files
        original_mtime=next(iter(fresh_files)).stat().st_mtime
        time.sleep(.8);before=set(files())
        revise(b,draft,color=[0,1,0,1]);assert paint(b)==green
        assert q(b)['queries_completed']==1 and q(b)['hits']==1,q(b)
        reused_files=set(files())-before;assert len(reused_files)==1,reused_files
        entry=next(iter(reused_files))
        assert entry.stat().st_mtime<=original_mtime+.050
    with renderer(root,epoch='restart',ttl=RESTART_TTL) as b:
        assert paint(b,'HIT')==green
        assert q(b)['queries_completed']==0,q(b)
    assert entry.parent==root/'projects'/'.tile-cache-v1' and entry.is_file() and not entry.is_symlink()
    stamp=entry.stat();expired=time.time()-RESTART_TTL-1
    os.utime(entry,(stamp.st_atime,expired))
    with renderer(root,epoch='restart',ttl=RESTART_TTL) as b:
        assert paint(b)==green and q(b)['queries_completed']==1,q(b)
        assert disk(b)['project_entries']==1 and paint(b,'HIT')==green
    with renderer(root,epoch='restart',ttl=RESTART_TTL,source_epoch='data-v2') as b:
        assert paint(b)==green and q(b)['queries_completed']==1,q(b)
    with renderer(root,reuse='0',epoch='conservative') as b:
        assert q(b)['disk_miss_reuse'] is False
        assert paint(b)==green
        revise(b,draft,color=[0,0,1,1]);blue=paint(b);color(blue,(0,0,255,255))
        assert q(b)['queries_completed']==2 and q(b)['hits']==0,q(b)
    with renderer(root,reuse='1',diskmode='write',epoch='live') as b:
        assert paint(b)==blue and paint(b)==blue
        assert q(b)['queries_completed']==2 and q(b)['hits']==0,q(b)
        assert disk(b)['hits']==0,disk(b)
    with renderer(root,reuse='1',querymode='write',epoch='query-write') as b:
        assert not q(b)['disk_miss_reuse']
        assert paint(b)==blue
        revise(b,draft,color=[1,0,1,1]);magenta=paint(b);color(magenta,(255,0,255,255))
        assert q(b)['queries_completed']==2 and q(b)['hits']==0,q(b)
    print('PostGIS / disk PNG PASS: red→yellow without SQL, exact warm bytes, source age not renewed, expired miss not stored, explicit fresh/filter SQL, restart, conservative/default and write-only policies')
