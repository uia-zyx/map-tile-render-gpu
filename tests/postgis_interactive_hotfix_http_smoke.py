"""Disposable native PostGIS: 20k+ off-screen polygons, 2,895 big line
features, exact union fallback, concurrent preview and background-band policy.
No external DB or user data. Do not rely on timing alone: assert SQL counts,
cache counters, request-correlated logs, nonpartial and exact PNG.
"""
import concurrent.futures,contextlib,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.request
binary=pathlib.Path(sys.argv[1]).resolve();db=sys.argv[2];lon,lat=37.6031,54.2031

def xy(z):return int((lon+180)/360*(1<<z)),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*(1<<z))
def stats(table,operation=None):
    sql=f"SELECT COALESCE(sum(calls),0)::bigint FROM pg_stat_statements WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query LIKE '%{table}%' AND query NOT LIKE '%pg_stat_statements%'"
    if operation=='parent':sql+=" AND query LIKE '%ST_XMin(Box3D%'"
    # pg_stat_statements normalizes the literal '_query_members' key to
    # a parameter. Count the speculative CTE structure, not literal values.
    elif operation=='group':sql+=" AND query LIKE '%native_rows AS MATERIALIZED%' AND query NOT LIKE '%ST_XMin(Box3D%'"
    return int(subprocess.check_output(['docker','exec',db,'psql','-XAt','-U','postgres','-d','map_test','-c',sql],text=True).strip())

def req(base,path,body=None,method=None):
    q=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'})
    with urllib.request.urlopen(q,timeout=60) as r:return r.headers,r.read()

def obj(base,path,body=None,method=None):return json.loads(req(base,path,body,method)[1])
def health(base,scope):return obj(base,scope+'/healthz')['postgis_query_cache']
def render(base,scope,z,ids,fresh=False):
    x,y=xy(z);body={'renderer':'cpu','layers':[{'id':i,'opacity':1} for i in ids],'recover_sources':True,'fresh':fresh}
    started=time.perf_counter();h,png=req(base,scope+f'/composite/{z}/{x}/{y}.png',body);assert h.get('x-map-cache')=='MISS';return png,int(h['x-map-request-id']),bool(h.get('x-map-partial')),1000*(time.perf_counter()-started)
def events(root):
    return [v['fields'] for line in (root/'server.log').read_text().splitlines() if line.startswith('{') for v in [json.loads(line)] if v.get('target')=='map_observability']
def await_pred(fn,seconds=4):
    end=time.monotonic()+seconds
    while time.monotonic()<end:
        v=fn()
        if v:return v
        time.sleep(.05)
    raise AssertionError('condition did not resolve')
@contextlib.contextmanager
def server(root,tight=1,parent='off',batch=1,fanout='auto',large_render=1):
    with socket.socket() as s:s.bind(('127.0.0.1',0));port=s.getsockname()[1]
    base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
    env.update(MAP_CONFIG=str(root/'config.json'),MAP_PROJECTS_DIR=str(root/'projects'),MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0',MAP_POSTGIS_AUTO_BATCH=str(batch),MAP_POSTGIS_TIGHT_POLYGON_BOUNDS=str(tight),MAP_POSTGIS_LARGE_RENDER=str(large_render),MAP_DISK_TILE_CACHE_MODE='off',MAP_POSTGIS_PARENT_ZOOM=parent,MAP_POSTGIS_PARENT_INTERACTIVE_POLICY='background',MAP_POSTGIS_PARENT_DISK_DIR=str(root/'parent-cache'),MAP_POSTGIS_PARENT_DISK_MAX_MIB='32',MAP_POSTGIS_QUERY_CACHE_EPOCH='hotfix-fixture',MAP_RENDER_MAX_ACTIVE='2',MAP_RENDER_SOURCE_FANOUT=fanout,MAP_RENDER_QUEUE_WAIT_MS='2000',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
    env.pop('RUST_LOG',None)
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
            log.seek(0); print(log.read()[-15000:]);raise
        finally:proc.terminate();proc.wait(timeout=10)

def install(base,scope,sources,nodes):
    obj(base,scope,{'title':scope.split('/')[-1],'clone_configured':False},'POST');obj(base,scope,{'title':scope.split('/')[-1],'sources':sources,'nodes':nodes},'PUT')
def source(id,table):return {'kind':'catalog','id':id,'source_id':'fixture','table_id':table}
def node(id,src,style,minz=0,maxz=22,value=None):
    n={'kind':'layer','id':id,'title':id,'source_id':src,'style':style,'min_zoom':minz,'max_zoom':maxz}
    if value is not None:n['filter']={'op':'eq','column':'category','value':value}
    return n

with tempfile.TemporaryDirectory() as work:
    root=pathlib.Path(work);tables=('halo_dense_poly','byte_dense_lines','parent_base','parent_detail')
    cfg={'renderer':'cpu','layers':[], 'catalog':{'sources':[{'id':'fixture','title':'Fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':t,'schema':'map_tile_test','table':t,'geometry_column':'geom'} for t in tables]}]}}
    (root/'config.json').write_text(json.dumps(cfg));poly={'fill':[0,0.7,0,1.0],'stroke':[1,0,0,1],'width':2,'generalize':False};line={'stroke':[1,0,0,1],'width':3,'generalize':False};blue={**line,'stroke':[0,0,1,1]};point={'point':[1,0,0,1],'radius':5,'generalize':False}
    scope='/api/projects/huge-halo';oracle_scope='/api/projects/halo-oracle';group='/api/projects/byte-group';band='/api/projects/bands'
    # Isolate the historical tight-BBOX cap regression comparison: detailed
    # polygon large-stream admission has its own independent native and HTTP
    # oracle, and must not hide this deliberate legacy-cap failure.
    with server(root,tight=0,batch=0,large_render=0) as base:
        install(base,scope,[source('src','halo_dense_poly')],[node('poly','src',poly,16,20)])
        install(base,oracle_scope,[source('src','halo_dense_poly')],[node('poly','src',poly,16,20,'target')])
        p,rid,partial,_=render(base,scope,18,['poly']);assert partial
        e=await_pred(lambda:next((e for e in events(root) if e.get('request_id')==rid and e.get('message')=='postgis_budget'),None));assert e['operation']=='direct_tile' and e['selected_features']==20001 and e['feature_limit']==20000,e
        oracle=render(base,oracle_scope,18,['poly'])[0]
        install(base,group,[source('src','byte_dense_lines')],[node('a','src',line,value='a'),node('b','src',blue,value='b')]);line_oracle=render(base,group,18,['a','b'])[0]
        assert oracle!=p
    with server(root,tight=1,batch=1,large_render=0) as base:
        p,rid,partial,ms=render(base,scope,18,['poly']);assert p==oracle and not partial
        await_pred(lambda:any(e.get('request_id')==rid and e.get('message')=='postgis_geometry_only_bounds' for e in events(root)))
        # True 2,895 nontrivial native lines exceed speculative byte budget;
        # exact two leaf queries preserve every matching geometry and pixels.
        first=health(base,group);before=stats('byte_dense_lines','group');p,rid,partial,elapsed=render(base,group,18,['a','b']);assert p==line_oracle and not partial
        after=health(base,group);assert after['batch_queries_started']-first['batch_queries_started']==1 and after['batch_fallbacks']-first['batch_fallbacks']==1,after
        await_pred(lambda:stats('byte_dense_lines','group')==before+1,2)
        assert stats('byte_dense_lines','group')-before==1
        assert sum(e.get('request_id')==rid and e.get('stage')=='postgis_query' and e.get('outcome')=='ok' for e in events(root))==3
        e=await_pred(lambda:next((e for e in events(root) if e.get('request_id')==rid and e.get('message')=='postgis_budget'),None));assert e['operation']=='group_batch' and e['bytes_measured'] and e['selected_features']==2897 and e['selected_bytes']>6291456,e
        before=stats('byte_dense_lines','group');p,rid,partial,repeat=render(base,group,18,['a','b']);assert p==line_oracle and not partial and stats('byte_dense_lines','group')==before
        assert sum(e.get('request_id')==rid and e.get('stage')=='postgis_query' and e.get('outcome')=='ok' for e in events(root))==2
        assert health(base,group)['batch_budget_cooldown_skips']>=1
        print('DENSE NATIVE: ordinary 20001 -> visible exact polygon oracle, union rejected by bytes then no second union; ms',round(ms,2),round(elapsed,2),round(repeat,2),'union bytes',e['selected_bytes'],flush=True)
    # Identical requests share the same exact union while it is active.
    # A disposable real DB table lock holds the query long enough to make
    # overlap deterministic; no sleep hook or simulated source in renderer.
    def sql(statement):return subprocess.check_output(['docker','exec',db,'psql','-XAt','-U','postgres','-d','map_test','-c',statement],text=True).strip()
    @contextlib.contextmanager
    def held(seconds):
        proc=subprocess.Popen(['docker','exec',db,'psql','-XAt','-U','postgres','-d','map_test','-c',
          f"BEGIN; LOCK TABLE map_tile_test.parent_base IN ACCESS EXCLUSIVE MODE; SELECT pg_sleep({seconds}); COMMIT"],stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
        try:
            await_pred(lambda:sql("SELECT count(*) FROM pg_locks WHERE relation='map_tile_test.parent_base'::regclass AND mode='AccessExclusiveLock' AND granted")=='1')
            yield
        finally:
            assert proc.wait(timeout=10)==0,proc.stderr.read()
    scope2='/api/projects/concurrent-union'
    def filtered(id,value,style):
        n=node(id,'src',style);n['filter']={'op':'eq','column':'id','value':value};return n
    nodes2=[filtered('a','a',point),filtered('b','b',{**point,'point':[0,0,1,1]})]
    perf='/api/projects/source-fanout'
    fan_nodes=[filtered('layer'+str(i),['a','b','c'][i%3],{**point,'point':[i/8,0.5,1-i/8,1]}) for i in range(8)]
    fan_ids=[n['id'] for n in fan_nodes]
    def fan_bench(base,expected):
        import statistics
        times=[];result=None
        for _ in range(5):
            before=health(base,perf);p,rid,partial,elapsed=render(base,perf,18,fan_ids)
            assert not partial
            assert health(base,perf)['queries_completed']-before['queries_completed']==8
            e=await_pred(lambda:next((e for e in events(root) if e.get('request_id')==rid and e.get('message')=='composite_source_fanout'),None))
            assert e['source_fanout']==expected,e
            if result is None:result=p
            assert result==p;times.append(elapsed)
        return result,statistics.median(times)
    with server(root,batch=0,fanout='auto') as base:
        install(base,scope2,[source('src','parent_base')],nodes2)
        independent=render(base,scope2,18,['a','b'])[0]
        install(base,perf,[source('src','parent_base')],fan_nodes)
        fan_oracle,baseline=fan_bench(base,2)
    with server(root,batch=0,fanout='4') as base:
        after_png,after_ms=fan_bench(base,4);assert after_png==fan_oracle
        print('SOURCE FANOUT NATIVE: ordered exact PNG, 8 spatial reads each; median auto(2)->explicit(4) tasks ms',round(baseline,2),round(after_ms,2),flush=True)
    with server(root,batch=1) as base:
        before=health(base,scope2);native=stats('parent_base','group')
        with held(.9):
            import threading
            barrier=threading.Barrier(2)
            def same(_):barrier.wait();return render(base,scope2,18,['a','b'])
            with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
                results=list(pool.map(same,range(2)))
        assert all(p==independent and not partial for p,_,partial,_ in results)
        after=health(base,scope2)
        assert after['batch_queries_started']-before['batch_queries_started']==1,after
        assert after['batch_coalesced']-before['batch_coalesced']==1,after
        await_pred(lambda:stats('parent_base','group')==native+1,2)
        assert stats('parent_base','group')==native+1
        # The speculative lock/statement timeout must fall back to complete
        # exact reads, then skip the failed union on the repeat.
        before=after
        with held(3.0):
            p,rid,partial,elapsed=render(base,scope2,18,['a','b'])
        assert p==independent and not partial
        after=health(base,scope2)
        assert after['batch_queries_started']-before['batch_queries_started']==1 and after['batch_fallbacks']-before['batch_fallbacks']==1,after
        e=await_pred(lambda:next((e for e in events(root) if e.get('request_id')==rid and e.get('stage')=='postgis_group' and e.get('outcome')=='query_timeout'),None))
        p,rid,partial,repeat=render(base,scope2,18,['a','b']);assert p==independent and not partial
        final=health(base,scope2);assert final['batch_queries_started']==after['batch_queries_started'] and final['batch_speculative_cooldown_skips']>after['batch_speculative_cooldown_skips'],final
        assert final['queries_completed']-after['queries_completed']==2
        print('CONCURRENT UNION NATIVE: two concurrent complete identical previews, 1 actual group SELECT; speculative timeout falls back exact, repeat skips union; HTTP ms',round(elapsed,2),round(repeat,2),flush=True)
    with server(root,tight=1,parent='1,4,8,12,16') as base:
        install(base,band,[source('poly','halo_dense_poly'),source('point','parent_base'),source('latent','parent_detail')],[node('overview','point',point,1,7),node('poly','poly',poly,16,20),node('latent','latent',point,19,20)])
        result=render(base,band,4,['overview']);assert not result[2]
        ph=lambda:health(base,band)['parent']
        await_pred(lambda:ph().get('coverage') and ph()['coverage']['tile'][0]==4)
        coverage=ph()['coverage'];assert {r['id'] for r in coverage['layers']}=={'overview'},coverage
        await_pred(lambda:ph()['background_finished']>=1)
        # All concurrent requests remain exact and complete. No speculative
        # parent SQL appears under any foreground request id.
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            results=list(pool.map(lambda _:render(base,band,18,['poly']),range(4)))
        assert all(p==oracle and not partial for p,_,partial,_ in results)
        rids={rid for _,rid,_,_ in results};rows=events(root)
        assert not any(e.get('request_id') in rids and (e.get('operation')=='parent_probe' or e.get('message')=='parent_block_rejected') for e in rows),rows[-20:]
        assert ph()['interactive_policy']=='background' and ph()['foreground_exact_fallbacks']>=5,ph()
        # Once foreground is idle, parent plan only includes same-band
        # visible/future-visible sources; dense probe may reject safely.
        if not ph().get('coverage') or ph()['coverage']['tile'][0]!=16:
            assert render(base,band,18,['poly'])[0]==oracle
        await_pred(lambda:ph().get('coverage') and ph()['coverage']['tile'][0]==16)
        assert {r['id'] for r in ph()['coverage']['layers']}=={'poly','latent'},ph()
        assert ph()['background_started']>=1
        print('BACKGROUND PRIORITY PASS: four concurrent nonpartial exact previews, no foreground parent SQL, correct band-local latent visibility. HTTP ms',[round(r[3],2) for r in results],flush=True)
