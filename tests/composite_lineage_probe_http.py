#!/usr/bin/env python3
"""Actual 43-leaf saved project: shared physical revision probes, exact PNG,
same persistent cache across old/new process, parallel throughput and revocation."""
import collections,concurrent.futures,contextlib,hashlib,io,json,math,os,pathlib,socket,statistics,subprocess,sys,tempfile,time,urllib.request,urllib.error
from PIL import Image
old,new,oracle=map(lambda p:pathlib.Path(p).resolve(),sys.argv[1:4])
container=sys.argv[4]
generation='42ab12cd34ef5678'
schema='map_region_'+generation
project='/api/projects/lineage-probe'
lon,lat=37.6031,54.2031
z=18
x=int((lon+180)/360*(1<<z));y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*(1<<z))
ids=['leaf%02d'%i for i in range(43)]
def sql(query):
    return subprocess.check_output(['docker','exec',container,'psql','-XAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','map_test','-c',query],text=True).strip()
def spatial_queries():
    return int(sql("SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query LIKE '%"+schema+"%' AND query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT LIKE '%pg_stat_statements%'"))
def digest(png):return hashlib.sha256(png).hexdigest()
def pct(values,p):return sorted(values)[math.ceil(len(values)*p)-1]
sql(f"""CREATE SCHEMA {schema};
CREATE TABLE {schema}.planet_osm_polygon (id text PRIMARY KEY,way geometry(Polygon,3857) NOT NULL);
INSERT INTO {schema}.planet_osm_polygon VALUES ('one',ST_Buffer(ST_Transform(ST_SetSRID(ST_MakePoint({lon},{lat}),4326),3857),7)),
 ('two',ST_Buffer(ST_Transform(ST_SetSRID(ST_MakePoint({lon+0.00015},{lat}),4326),3857),7));
CREATE INDEX ON {schema}.planet_osm_polygon USING gist(way); ANALYZE {schema}.planet_osm_polygon;
GRANT USAGE ON SCHEMA {schema} TO map_reader; GRANT SELECT ON {schema}.planet_osm_polygon TO map_reader""")
try:
 with tempfile.TemporaryDirectory() as work:
    root=pathlib.Path(work);pointer=root/'active-generation';pointer.write_text(generation)
    cfg={'renderer':'cpu','layers':[],'catalog':{'sources':[{'id':'regional','title':'Lineage fixture','dsn_env':'MAP_REGION_DSN','tables':[{'id':'points','schema':schema,'table':'planet_osm_polygon','geometry_column':'way'}]}]}}
    (root/'config.json').write_text(json.dumps(cfg))
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
    env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_REGION_DSN=env['MAP_TILE_TEST_POSTGIS_DSN'],MAP_POSTGIS_FINAL_STATIC_GENERATION=generation,MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_POSTGIS_PARENT_ZOOM='14',MAP_POSTGIS_PARENT_MAX_ZOOM='22',MAP_POSTGIS_PARENT_TTL_SECS='300',MAP_POSTGIS_PARENT_DISK_DIR=str(root/'parent-cache'),MAP_POSTGIS_PARENT_DISK_MAX_MIB='unlimited',MAP_POSTGIS_EXACT_DISK='1',MAP_POSTGIS_EXACT_DISK_DIR=str(root/'exact-cache'),MAP_POSTGIS_EXACT_DISK_MAX_MIB='unlimited',MAP_POSTGIS_EXACT_DISK_RESERVE_MIB='256',MAP_POSTGIS_PARENT_INTERACTIVE_POLICY='eager',MAP_POSTGIS_QUERY_CACHE_TTL_SECS='30',MAP_POSTGIS_QUERY_CACHE_MODE='read-write',MAP_POSTGIS_QUERY_CACHE_EPOCH='lineage-probe',MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_DIR=str(root/'png-cache'),MAP_DISK_TILE_CACHE_MAX_MIB='unlimited',MAP_DISK_TILE_CACHE_RESERVE_MIB='256',MAP_DISK_TILE_CACHE_TTL_SECS='86400',MAP_DISK_TILE_CACHE_EPOCH='lineage-probe',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
    env.pop('RUST_LOG',None)
    body={'renderer':'cpu','layers':[{'id':i}for i in ids],'recover_sources':True}
    def call(path,body=None,method=None):
        req=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'})
        tick=time.perf_counter()
        try:r=urllib.request.urlopen(req,timeout=65)
        except urllib.error.HTTPError as e:r=e
        with r:return r.status,r.headers,r.read(),(time.perf_counter()-tick)*1000
    def obj(path,body=None,method=None):
        code,_,data,_=call(path,body,method);assert code==200,(path,code,data[:400]);return json.loads(data)
    def render():
        code,h,png,ms=call(project+f'/composite/{z}/{x}/{y}.png',body)
        assert code==200 and h.get('X-Map-Partial')!='true',(code,png[:400])
        assert png[:8]==b'\x89PNG\r\n\x1a\n'
        return h.get('X-Map-Cache'),png,ms,int(h['X-Map-Request-Id'])
    def probes():
        h=obj(project+'/healthz')['postgis_query_cache']
        return [h['parent']['disk']['revision_probes'],h['exact_disk']['disk']['revision_probes']]
    def logs(name):
        return [json.loads(l)['fields'] for l in (root/(name+'.log')).read_text().splitlines() if l.startswith('{') and 'map_observability' in l]
    @contextlib.contextmanager
    def boot(binary,name):
        with (root/(name+'.log')).open('a') as log:
            proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
            try:
                for _ in range(200):
                    assert proc.poll() is None
                    try:
                        if obj('/healthz')['status']=='ok':break
                    except OSError:pass
                    time.sleep(.15)
                else:raise AssertionError('renderer readiness')
                yield
            except Exception:
                print((root/(name+'.log')).read_text()[-24000:],file=sys.stderr);raise
            finally:
                proc.terminate();proc.wait(20)
    def bench(name,original,optimized):
        report=[]
        before_sql=spatial_queries()
        for workers in (1,2,4,8):
            start_probes=probes();tick=time.perf_counter()
            with concurrent.futures.ThreadPoolExecutor(workers) as pool:
                rows=list(pool.map(lambda _:render(),range(24)))
            wall=(time.perf_counter()-tick)*1000
            end_probes=probes()
            assert all(hit=='HIT' and png==original for hit,png,_,_ in rows)
            rs=[r[2] for r in rows];rids={r[3] for r in rows}
            events=[e for e in logs(name) if e.get('request_id') in rids and e.get('message')=='composite_lineage']
            if optimized:
                assert len(events)==48,events
                assert all(e['postgis_dependencies']==43 and e['attestation_probes']==1 and e['parent_revision_probes']==1 and e['exact_revision_probes']==1 for e in events),events[:2]
            report.append({'workers':workers,'requests':24,'p50_ms':statistics.median(rs),'p95_ms':pct(rs,.95),'wall_ms':wall,
                'parent_revision_probes':end_probes[0]-start_probes[0],'exact_revision_probes':end_probes[1]-start_probes[1]})
        assert spatial_queries()==before_sql,'warm PNG requests performed spatial SQL'
        return report
    with boot(old,'old-first'):
        obj(project,{'title':'Lineage fixture','clone_configured':False},'POST')
        nodes=[{'kind':'layer','id':name,'title':name,'source_id':'source','filter':{'op':'eq','column':'id','value':'one' if i%2==0 else 'two'},'min_zoom':1,'max_zoom':22,'style':{'fill':[1,0,0,1] if i%2==0 else [0,1,0,1],'stroke':[0,0,0,0],'width':0,'point':[0,0,0,0],'radius':0,'generalize':False}} for i,name in enumerate(ids)]
        obj(project,{'title':'Lineage fixture','sources':[{'kind':'catalog','id':'source','source_id':'regional','table_id':'points'}],'nodes':nodes},'PUT')
        hit,original,_,_=render();assert hit=='MISS' and Image.open(io.BytesIO(original)).convert('RGBA').getchannel('A').getbbox()
        assert render()[:2]==('HIT',original)
        a=bench('old-first',original,False)
    # The persistent namespace deliberately binds the executable SHA256.
    # Upgrading the binary must miss even when source lineage is identical.
    with boot(old,'old-restart'):
        assert render()[:2]==('HIT',original),'baseline restart changed persisted cache'
    with boot(new,'new'):
        assert render()[:2]==('MISS',original),'engine-build fence or native PNG parity failed'
        assert render()[:2]==('HIT',original)
        b=bench('new',original,True)
    with boot(new,'new-restart'):
        assert render()[:2]==('HIT',original),'candidate restart changed persisted cache'
    with boot(old,'old-repeat'):
        assert render()[:2]==('HIT',original)
        c=bench('old-repeat',original,False)
    for older,updated,repeat in zip(a,b,c):
        assert older['parent_revision_probes']>updated['parent_revision_probes']*10 and repeat['parent_revision_probes']>updated['parent_revision_probes']*10,(older,updated,repeat)
        assert older['exact_revision_probes']>updated['exact_revision_probes']*10 and repeat['exact_revision_probes']>updated['exact_revision_probes']*10,(older,updated,repeat)
    with boot(new,'invalidation'):
        pointer.write_text('ffffffffffffffff')
        code,h,png,_=call(project+f'/composite/{z}/{x}/{y}.png',body)
        assert h.get('X-Map-Cache')!='HIT',(code,h,png[:100])
        pointer.write_text(generation)
        assert render()[:2]==('HIT',original)
        sql(f"UPDATE {schema}.planet_osm_polygon SET way=ST_Translate(way,100000,100000) WHERE id='one'")
        obj(project+'/query-cache/clear/'+ids[0],{},'POST')
        hit,changed,_,_=render();assert hit=='MISS' and changed!=original
        assert render()[:2]==('HIT',changed)
    with boot(new,'restart-after-mutation'):
        assert render()[:2]==('HIT',changed)
    # Separate diagnostic-only executable compares the *actual* source stamp
    # to the old implementation in process, without logging stable hashes.
    with boot(oracle,'source-stamp-oracle'):
        assert render()[:2]==('MISS',changed)
        assert render()[:2]==('HIT',changed)
        assert sum(e.get('message')=='lineage_exact_stamp_oracle' for e in logs('source-stamp-oracle'))>=2
    print('COMPOSITE_LINEAGE_HTTP_PASS',json.dumps({'original_sha256':digest(original),'changed_sha256':digest(changed),'old':a,'new':b,'old_repeat':c,'warm_sql':0,'engine_build_fence':True,'legacy_source_stamp_exact':True,'same_build_restart_hit':True,'pointer_revoked':True,'source_clear_restart':True}))
finally:
 sql('DROP SCHEMA '+schema+' CASCADE')
