"""Native exact/parent source scene cache; fixture is disposable, read-only."""
import contextlib,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.request
binary=pathlib.Path(sys.argv[1]).resolve();db=sys.argv[2]
def stats():
    return int(subprocess.check_output(['docker','exec',db,'psql','-XAt','-U','postgres','-d','map_test','-c',"SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT LIKE '%pg_stat_statements%'"],text=True).strip())

def req(base,path,body=None,method=None):
    q=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'})
    with urllib.request.urlopen(q,timeout=60) as r:return r.headers,r.read()

def obj(base,path,body=None,method=None):return json.loads(req(base,path,body,method)[1])
@contextlib.contextmanager
def server(root,mode,parent=False,ttl=30):
    with socket.socket() as s:s.bind(('127.0.0.1',0));port=s.getsockname()[1]
    base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
    env.update(MAP_CONFIG=str(root/'config.json'),MAP_PROJECTS_DIR=str(root/'projects'),MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_POSTGIS_QUERY_CACHE_TTL_SECS=str(ttl),MAP_POSTGIS_SCENE_CACHE_MIB=str(mode),MAP_DISK_TILE_CACHE_MODE='off',MAP_POSTGIS_PARENT_ZOOM='14' if parent else 'off',MAP_POSTGIS_PARENT_DISK_DIR=str(root/'parent-cache'),MAP_POSTGIS_PARENT_DISK_MAX_MIB='16',MAP_POSTGIS_QUERY_CACHE_EPOCH='scene-fixture-1')
    with (root/'server.log').open('w+') as log:
        proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(150):
                assert proc.poll() is None
                try:
                    if obj(base,'/healthz')['status']=='ok':break
                except OSError:pass
                time.sleep(.15)
            else:raise AssertionError('renderer readiness')
            yield base
        except BaseException:
            log.seek(0); print(log.read()[-5000:]);raise
        finally:proc.terminate();proc.wait(timeout=10)

with tempfile.TemporaryDirectory() as work:
    root=pathlib.Path(work)
    style={'fill':[0,0.7,0,0.5],'stroke':[1,0,0,1],'width':2,'generalize':False}
    cfg={'renderer':'cpu','layers':[], 'catalog':{'sources':[{'id':'fixture','title':'Fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':'geom','schema':'map_tile_test','table':'parent_geom','geometry_column':'geom'}]}]}}
    (root/'config.json').write_text(json.dumps(cfg))
    scope='/api/projects/scene';draft={'title':'scene','sources':[{'kind':'catalog','id':'src','source_id':'fixture','table_id':'geom'}],'nodes':[{'kind':'layer','id':'a','title':'a','source_id':'src','style':style}]}
    lon,lat,z=37.6031,54.2031,18;n=1<<z;x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
    tile=f'{scope}/composite/{z}/{x}/{y}.png';body={'layers':[{'id':'a','opacity':1.0}],'renderer':'cpu'}
    green={**body,'layers':[{'id':'a','style':{**style,'stroke':[0,0,1,1],'fill':[0,0,1,1]}}]}
    fresh={**body,'recover_sources':True,'fresh':True}
    def render(base,b=body,t=tile):
        h,png=req(base,t,b);assert h.get('x-map-cache')=='MISS' and not h.get('x-map-partial');return png
    def health(base):return obj(base,scope+'/healthz')['postgis_query_cache']
    oracle={}
    with server(root,0) as base:
        obj(base,scope,{'title':'scene','clone_configured':False},'POST');obj(base,scope,draft,'PUT')
        oracle['base']=render(base);oracle['style']=render(base,green);assert oracle['base']!=oracle['style'];assert health(base)['scenes']['enabled']==False
    for parent in (False,True):
        with server(root,8,parent) as base:
            initial=stats();assert render(base)==oracle['base'];after=stats();assert after==initial+1,(parent,initial,after,health(base));h=health(base);assert h['scenes']['entries']==1 and h['scenes']['misses']==1,h
            assert render(base,green)==oracle['style'];assert render(base)==oracle['base'];h=health(base)
            assert stats()==after and h['scenes']['hits']==2 and h['scenes']['accounted_bytes']>0,h
            # Distinct exact child bbox cannot retrieve the original scene.
            adjacent=f'{scope}/composite/{z}/{x+1}/{y}.png';before=h['scenes']['misses'];render(base,t=adjacent);h=health(base);assert h['scenes']['misses']==before+1,h
            # Fresh bypass must query and must not return an old prepared scene.
            before=stats();hits=h['scenes']['hits'];assert render(base,fresh)==oracle['base'];h=health(base);assert stats()==before+1 and h['scenes']['hits']==hits,h
            assert h['bytes_all_scopes']<=h['max_bytes_all_scopes'] and h['scenes']['accounted_bytes']<=h['scenes']['max_bytes_per_scope']
            # Different project/filter never shares scene or bytes.
            other=scope+('-parent-other' if parent else '-exact-other');obj(base,other,{'title':'other','clone_configured':False},'POST');changed=json.loads(json.dumps(draft));changed['nodes'][0]['filter']={'op':'eq','column':'id','value':'does-not-exist'};obj(base,other,changed,'PUT')
            other_png=render(base,t=tile.replace(scope,other));assert other_png!=oracle['base'];sh=obj(base,other+'/healthz')['postgis_query_cache']['scenes'];assert sh['hits']==0,sh
    # TTL expiration does not mask fresh SQL; no final PNG cache in previews.
    with server(root,8,False,ttl=1) as base:
        assert render(base)==oracle['base'];before=stats();time.sleep(1.15);assert render(base)==oracle['base'];h=health(base);assert stats()==before+1 and h['scenes']['hits']==0,h
    print('POSTGIS SCENE CACHE PASS: native exact and parent bbox/zoom scene identity, independent paint, fresh SQL, TTL, scope/filter isolation, quota and exact PNG')
