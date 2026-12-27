"""One real PostGIS union SELECT per compatible query group and exact fallback."""
import contextlib,copy,io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time
import urllib.error,urllib.parse,urllib.request
from PIL import Image
BIN=pathlib.Path(sys.argv[1]).resolve(); ROOT=pathlib.Path(__file__).resolve().parents[1]
DSN=os.environ['MAP_TILE_TEST_POSTGIS_DSN']; P='/api/projects/grouped'; WORLD=20037508.342789244

def call(b,path,method='GET',body=None,revision=None,want=200):
    req=urllib.request.Request(b+path,method=method,data=json.dumps(body).encode() if body is not None else None,headers={'Content-Type':'application/json',**({'If-Match':'"'+revision+'"'} if revision else {})})
    try:
        with urllib.request.urlopen(req,timeout=60) as r:status,headers,data=r.status,r.headers,r.read()
    except urllib.error.HTTPError as e:status,headers,data=e.code,e.headers,e.read()
    assert status==want,(path,status,data[:300]);return headers,data

def obj(b,path,method='GET',body=None,revision=None,want=200):return json.loads(call(b,path,method,body,revision,want)[1])
def pixel(lon,lat):return (int((lon+180)/360*256),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*256))
def color(raw,lonlat,expected):
    actual=Image.open(io.BytesIO(raw)).convert('RGBA').getpixel(pixel(*lonlat));assert actual==expected,(lonlat,actual,expected)
def shared(b,path=P,style=None):
    if style is None:return call(b,path+'/composite/0/0/0.png?layers=red,blue&renderer=cpu')[1]
    return call(b,path+'/composite/0/0/0.png','POST',{'layers':style,'renderer':'cpu'})[1]
def wms(b,path=P):
    q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=f'{-WORLD},{-WORLD},{WORLD},{WORLD}',WIDTH=256,HEIGHT=256,LAYERS='red,blue',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',renderer='cpu'))
    return call(b,path+'/wms?'+q)[1]

@contextlib.contextmanager
def server(root,mode,manual=False,public=False,auto=False):
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    b=f'http://127.0.0.1:{port}'; env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_TILE_TEST_POSTGIS_DSN=DSN,MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_CONFIG=str(root/'config.json'),MAP_PROJECTS_DIR=str(root/'projects'),MAP_WEB_DIST=str(ROOT/'web/dist'),MAP_AI_ENABLE='0',MAP_POSTGIS_QUERY_CACHE_MODE=mode,MAP_POSTGIS_QUERY_CACHE_TTL_SECS='30',MAP_DISK_TILE_CACHE_MODE='off',MAP_POSTGIS_PARENT_ZOOM='off',MAP_MANUAL_SQL='1' if manual else '0',MAP_PUBLIC_VIEWER='1' if public else '0',MAP_POSTGIS_AUTO_BATCH='1' if auto else '0')
    # Public viewer deliberately cannot start with project storage enabled.
    # Exercise its actual HTTP guard in a valid public configuration.
    if public:env.pop('MAP_PROJECTS_DIR')
    with (root/'server.log').open('a+') as log:
        proc=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(240):
                assert proc.poll() is None,'renderer exited'
                try:
                    if obj(b,'/healthz')['status']=='ok':break
                except OSError:pass
                time.sleep(.15)
            else:raise AssertionError('renderer readiness')
            yield b
        except Exception:
            log.seek(0); print(log.read()[-6000:]);raise
        finally:proc.terminate();proc.wait(timeout=15)

def eq(c,v):return {'op':'eq','column':c,'value':v}
def node(id,c,filter):return {'kind':'layer','id':id,'source_id':'source','title':id,'style':{'point':c,'radius':5},'visible':True,'opacity':1,'filter':filter}
red=[1,0,0,1];blue=[0,0,1,1]
with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d);(root/'projects').mkdir()
    (root/'base.geojson').write_text('{"type":"FeatureCollection","features":[]}')
    table_refs=[{'id':t,'schema':'map_tile_test','table':t,'geometry_column':'geom'} for t in ('query_group','parent_dense','overview_polygons','wkb_dense_lines','wkb_detail_polygons')]
    configured=[{'id':id,'title':id,'kind':'postgis','style':{'point':c,'radius':5},'postgis_simplify_m':m}
        for id,c,m in [('configured-red',red,2),('configured-blue',blue,2),('configured-other',blue,3)]]
    configured += [{'id':id,'title':id,'kind':'postgis','style':{'fill':c,'generalize':True,
          'generalization':{'max_zoom':13,'min_polygon_bbox_px2':1,'aggregate_buildings':False}},'postgis_simplify_m':5}
        for id,c in [('coarse-large',red),('coarse-small',blue)]]
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','view':{'lon':0,'lat':0,'zoom':0},
        'layers':[{'id':'base','title':'Base','kind':'geojson','path':'base.geojson','style':{'point':red,'radius':5}}]+configured,
        'catalog':{'sources':[{'id':id,'title':id,'dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':table_refs}
                for id in ('fixture','other_fixture')],
            'trees':[{'source_id':'fixture','table_id':'query_group','nodes':[
                {'kind':'layer','layer_id':id,'filter':eq('category',category)}
                for id,category in [('configured-red','red'),('configured-blue','blue'),('configured-other','blue')]]},
                {'source_id':'fixture','table_id':'overview_polygons','nodes':[
                    {'kind':'layer','layer_id':id,'filter':eq('id',feature)}
                    for id,feature in [('coarse-large','P'),('coarse-small','S')]]}]}}))
    source={'kind':'catalog','id':'source','source_id':'fixture','table_id':'query_group'}
    draft={'title':'Shared query','view':{'lon':0,'lat':0,'zoom':0},'sources':[source], 'nodes':[{'kind':'group','id':'query','title':'Shared query','query_source_id':'source','filter':eq('enabled',True),'children':[node('red',red,eq('category','red')),node('blue',blue,{'op':'and','children':[{'op':'gte','column':'score','value':5},{'op':'is_null','column':'note'}]})]}]}
    def install(b,p,data):
        r=obj(b,p,'POST',{'title':data['title'],'clone_configured':False})
        return obj(b,p,'PUT',data,r['revision'])
    def stats(b,p=P):return obj(b,p+'/healthz')['postgis_query_cache']
    def count_native(table='query_group'):
        if len(sys.argv)<4:return None
        assert table in ('query_group','overview_polygons')
        sql=f"SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query LIKE '%map_tile_test%{table}%'"
        return int(subprocess.check_output(['docker','exec',sys.argv[3],'psql','-XAt','-U','postgres','-d','map_test','-c',sql],text=True).strip())
    with server(root,'off') as b:
        active=install(b,P,draft)
        req={'source_alias':'source','sql':'SELECT * FROM map_tile_test.query_group WHERE enabled = true'}
        assert obj(b,P+'/available-sources')['manual_sql'] is False
        call(b,P+'/manual-query/validate','POST',req,want=403)
        plain=copy.deepcopy(draft);del plain['nodes'][0]['query_source_id'];install(b,'/api/projects/plain',plain)
        start=stats(b);native=count_native();raw=shared(b);end=stats(b)
        if native is not None:assert count_native()-native==1

        assert end['queries_started']-start['queries_started']==1 and end['queries_completed']-start['queries_completed']==1,(start,end)
        assert raw==shared(b,'/api/projects/plain') and stats(b,'/api/projects/plain')['queries_completed']==2
        color(raw,(-95,-25),(255,0,0,255));color(raw,(-15,-25),(0,0,255,255));color(raw,(65,-25),(0,0,0,0));color(raw,(125,25),(0,0,255,255))
        start=stats(b);assert wms(b)==wms(b,'/api/projects/plain');assert stats(b)['queries_completed']-start['queries_completed']==1
        # A filtered leaf still has its exact individual source query and style.
        for id in ('red','blue'):
            assert call(b,P+'/tiles/'+id+'/0/0/0.png?renderer=cpu')[1]==call(b,'/api/projects/plain/tiles/'+id+'/0/0/0.png?renderer=cpu')[1]
        bad=copy.deepcopy(draft);bad['sources'].append({**source,'id':'other'});bad['nodes'][0]['children'][0]['source_id']='other'
        call(b,P,'PUT',bad,active['revision'],want=400)
        bad=copy.deepcopy(draft);bad['nodes'][0]['children']=[{'kind':'group','id':'nested','title':'nested','query_source_id':'source','children':[]}];call(b,P,'PUT',bad,active['revision'],want=400)
        bad=copy.deepcopy(draft);bad['sources']=[{'kind':'configured','id':'source','layer_id':'base'}];bad['nodes'][0].pop('filter');bad['nodes'][0]['children']=[];call(b,P,'PUT',bad,active['revision'],want=400)
        # Group budget (8001 rows) fails safely, each exact child remains valid.
        dense=copy.deepcopy(draft);dense['sources'][0]['table_id']='parent_dense';dense['nodes'][0].pop('filter')
        dense['nodes'][0]['children']=[node('red',red,eq('id','target')),node('blue',blue,{'op':'ne','column':'id','value':'target'})]
        install(b,'/api/projects/dense-group',dense);raw_dense=shared(b,'/api/projects/dense-group');ds=stats(b,'/api/projects/dense-group')
        assert ds['queries_started']==3 and ds['queries_completed']==2 and ds['query_failures']==1,ds
        dense['nodes'][0].pop('query_source_id');install(b,'/api/projects/dense-plain',dense);assert raw_dense==shared(b,'/api/projects/dense-plain')
        # Large ordinary exact child fallback: speculative group stays 8k;
        # its 25,001-row coarse layer succeeds completely without JSON cache.
        large=copy.deepcopy(draft);large['sources'][0]['table_id']='wkb_dense_lines';large['nodes'][0].pop('filter')
        large['nodes'][0]['children']=[node('red',red,{'op':'lte','column':'id','value':25001}),node('blue',blue,eq('id',25002))]
        # A dense point layer has an independent 16,384 shared-symbol
        # candidate ceiling; the native 25,001 point oracle remains intact.
        # This HTTP fixture exercises ordinary roads/streams without symbols.
        large['nodes'][0]['children'][0]['style']={'stroke':red,'width':4,'point':[0,0,0,0],'radius':0,'generalize':False}
        large['nodes'][0]['children'][1]['style']={'stroke':blue,'width':4,'point':[0,0,0,0],'radius':0,'generalize':False}
        install(b,'/api/projects/large-group',large)
        begin=time.perf_counter();raw_large=shared(b,'/api/projects/large-group');elapsed=(time.perf_counter()-begin)*1000
        ls=stats(b,'/api/projects/large-group');assert ls['queries_started']==3 and ls['queries_completed']==2 and ls['query_failures']==1,ls
        pixels=list(Image.open(io.BytesIO(raw_large)).convert('RGBA').getdata())
        assert (255,0,0,255) in pixels and (0,0,255,255) in pixels
        large['nodes'][0].pop('query_source_id');install(b,'/api/projects/large-plain',large)
        assert raw_large==shared(b,'/api/projects/large-plain')
        print(f'LARGE GROUP FALLBACK HTTP PASS group=1 rejected probe + 2 complete children, rows=25001+1, ms={elapsed:.1f}',flush=True)
        # Detailed z14 native polygon paint can exceed the old cap, with
        # exact full geometry and no partial image. Labels still use the
        # historical bounded path rather than expanding collision candidates.
        detail=copy.deepcopy(draft);detail['sources'][0]['table_id']='wkb_detail_polygons'
        detail['nodes'][0].pop('filter');detail['nodes'][0].pop('query_source_id')
        detail['nodes'][0]['children']=[node('red',red,{'op':'lte','column':'id','value':35001})]
        detail['nodes'][0]['children'][0]['style']={'fill':red,'stroke':[0,0,0,0],'width':0,'generalize':False}
        install(b,'/api/projects/detail-polygons',detail)
        begin=time.perf_counter()
        raw_detail=call(b,'/api/projects/detail-polygons/composite/14/9903/5126.png?layers=red&renderer=cpu')[1]
        detail_ms=(time.perf_counter()-begin)*1000
        assert Image.open(io.BytesIO(raw_detail)).convert('RGBA').getchannel('A').getextrema()[1]>0
        dd=stats(b,'/api/projects/detail-polygons')
        assert dd['queries_started']==dd['queries_completed']==1 and dd['query_failures']==0,dd
        labeled=copy.deepcopy(detail)
        labeled['nodes'][0]['children'][0]['style']['label']={'field':'name','size':12,'min_zoom':14}
        install(b,'/api/projects/detail-polygons-labeled',labeled)
        denied=obj(b,'/api/projects/detail-polygons-labeled/composite/14/9903/5126.png?layers=red&renderer=cpu',want=422)
        assert denied['code']=='feature_budget' and denied['stage']=='source' and denied['layer_id']=='red' and denied['retryable'] is False,denied
        print(f'DETAILED POLYGON HTTP PASS z14 rows=35001 fill-only ms={detail_ms:.1f}, active-label cap retained',flush=True)
        # More complex feature-zoom styles stay on ordinary SQL (no silent filtering).
        edit=[{'id':'red','style':{'point':red,'radius':5,'feature_zoom':{'field':'category','default_range':[1,22],'categories':{'red':[0,22]}}}},{'id':'blue','style':{'point':blue,'radius':5,'feature_zoom':{'field':'category','default_range':[0,22],'categories':{}}}}]
        start=stats(b);assert shared(b,style=edit)==shared(b,'/api/projects/plain',edit);assert stats(b)['queries_completed']-start['queries_completed']==2
    with server(root,'read-write',manual=True) as b:
        start=stats(b);assert shared(b)==raw;end=stats(b);assert end['queries_completed']-start['queries_completed']==1 and end['entries']==2,end
        # Changed style but same query and bounds must reuse exact leaf partitions.
        edit=[{'id':'red','style':{'point':[0,1,0,1],'radius':5}},{'id':'blue'}]
        start=stats(b);paint=shared(b,style=edit);color(paint,(-95,-25),(0,255,0,255));assert stats(b)['queries_completed']==start['queries_completed'],stats(b)
        # SQL-WHERE preview uses metadata only, never raw SQL or a spatial SELECT.
        assert obj(b,P+'/available-sources')['manual_sql'] is True
        endpoint=P+'/manual-query/validate'
        current=obj(b,P);start=stats(b);native=count_native()
        req={'source_alias':'source','sql':"WITH q AS (SELECT * FROM map_tile_test.query_group WHERE enabled = false) SELECT * FROM q WHERE id IN ('c','d') AND NOT (score < 0)"}
        checked=obj(b,endpoint,'POST',req)
        assert checked['executed'] is False and checked['template']['executed'] is False and checked['geometry_column']=='geom'
        assert '$1::boolean' in checked['template']['sql'] and "'c'" not in checked['template']['sql']
        assert checked['filter']=={'op':'and','children':[eq('enabled',False),{'op':'or','children':[eq('id','c'),eq('id','d')]},{'op':'gte','column':'score','value':0}]},checked
        assert stats(b)['queries_completed']==start['queries_completed']
        if native is not None:assert count_native()==native
        for sql in [
            'SELECT * FROM map_tile_test.query_group; DROP TABLE map_tile_test.query_group',
            'SELECT * FROM pg_catalog.pg_shadow',
            'SELECT * FROM map_tile_test.query_group UNION SELECT * FROM map_tile_test.parent_dense',
            'WITH q AS (DELETE FROM map_tile_test.query_group RETURNING *) SELECT * FROM q',
            'SELECT * FROM map_tile_test.query_group FOR UPDATE',
            'SELECT * FROM map_tile_test.query_group WHERE pg_sleep(1) IS NULL',
            'SELECT * FROM map_tile_test.query_group WHERE id = (SELECT id FROM map_tile_test.parent_dense LIMIT 1)',
            'SELECT * FROM map_tile_test.query_group WHERE unknown = 1',
            "SELECT * FROM map_tile_test.query_group WHERE score = 'not integer'",
        ]:call(b,endpoint,'POST',{'source_alias':'source','sql':sql},want=400)
        call(b,endpoint,'POST',{**req,'source_alias':'unknown'},want=400)
        assert obj(b,P)['revision']==current['revision']
        # Apply the validated typed AST, then the native renderer must use only
        # the source’s original geometry and grouped exact SQL selection.
        changed=current['active'];changed['nodes'][0]['filter']=checked['filter']
        obj(b,P,'PUT',changed,current['revision']);start=stats(b);after=shared(b)
        assert stats(b)['queries_completed']-start['queries_completed']==1
        color(after,(-95,-25),(0,0,0,0));color(after,(125,25),(0,0,0,0))
        # C matches both predicates: both isolated leaf colours must be present
        # and the later/higher-priority blue wins the shared collision. Compare
        # the complete image with the independent ordinary-group SQL oracle.
        color(call(b,P+'/tiles/red/0/0/0.png?renderer=cpu')[1],(65,-25),(255,0,0,255))
        color(call(b,P+'/tiles/blue/0/0/0.png?renderer=cpu')[1],(65,-25),(0,0,255,255))
        color(after,(65,-25),(0,0,255,255))
        ordinary=obj(b,'/api/projects/plain');plain_after=copy.deepcopy(changed);plain_after['nodes'][0].pop('query_source_id')
        obj(b,'/api/projects/plain','PUT',plain_after,ordinary['revision']);assert after==shared(b,'/api/projects/plain')
        ui={'title':'Query group browser','sources':[source],'nodes':[],'view':{'lon':0,'lat':0,'zoom':0}}
        install(b,'/api/projects/query-browser',ui)
        if len(sys.argv)>2:subprocess.run(['node',str(ROOT/'tests/query_group_browser_smoke.mjs'),b,sys.argv[2]],cwd=ROOT,check=True,timeout=120)
    # Independent queries with two separately declared project aliases, no
    # query group authored. Same authorized table + DSN and source catalog ID.
    ordinary_path='/api/projects/ordinary-auto'
    ordinary=copy.deepcopy(draft);ordinary['nodes'][0].pop('query_source_id')
    ordinary['sources'].append({**source,'id':'other-alias'})
    ordinary['nodes'][0]['children'][1]['source_id']='other-alias'
    # Same common source zoom filter; exact JSON strings and SQL null
    # semantics remain in the native query, not Rust membership comparisons.
    common_zoom={'field':'category','default_range':[0,22],'categories':{'red':[1,22]}}
    same_zoom=[{'id':name,'style':{'point':c,'radius':5,'feature_zoom':copy.deepcopy(common_zoom)}}
               for name,c in [('red',red),('blue',blue)]]
    other_zoom=copy.deepcopy(same_zoom);other_zoom[1]['style']['feature_zoom']['categories']={'blue':[1,22]}
    assert other_zoom[0]['style']['feature_zoom']!=other_zoom[1]['style']['feature_zoom']
    root_uri='/composite/0/0/0.png?layers=configured-red,configured-blue&renderer=cpu'
    root_different='/composite/0/0/0.png?layers=configured-red,configured-other&renderer=cpu'

    # Real overview polygon source: exact coarse bbox-area SQL from the
    # style must never accidentally be dropped by automatic membership.
    z=10;n=1<<z
    x=int((37.60+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(55.705)))/math.pi)/2*n)
    root_coarse=f'/composite/{z}/{x}/{y}.png?layers=coarse-large,coarse-small&renderer=cpu'
    diff_authority=copy.deepcopy(ordinary);diff_authority['sources'][1]['source_id']='other_fixture'
    # Eight separate thematic layer aliases and overlapping predicates.
    # Cache and saved PNG paths are disabled; all timings include actual
    # native PostGIS reads, CPU source parsing and compositing.
    heavy_path='/api/projects/auto-many-thematic'
    heavy={'title':'Many thematic layers','view':{'lon':0,'lat':0,'zoom':0},'sources':[],'nodes':[]}
    predicates=[eq('category','red'),eq('enabled',True),{'op':'is_null','column':'note'},eq('id','a'),
                {'op':'gte','column':'score','value':5},eq('enabled',False),eq('id','d'),{'op':'is_null','column':'category'}]
    for i,filter in enumerate(predicates):
        alias='theme-src-'+str(i);heavy['sources'].append({**source,'id':alias})
        layer=node('theme-'+str(i),[i/8,0.5,1-i/8,1],filter);layer['source_id']=alias
        heavy['nodes'].append(layer)
    def bench(b,expected):
        import statistics
        times=[];result=None
        body={'layers':[{'id':n['id'],'opacity':1} for n in heavy['nodes']],'renderer':'cpu'}
        for _ in range(3):
            native=count_native();before=stats(b,heavy_path);t=time.perf_counter()
            data=call(b,heavy_path+'/composite/0/0/0.png','POST',body)[1]
            times.append((time.perf_counter()-t)*1000)
            end=stats(b,heavy_path)
            assert end['queries_started']-before['queries_started']==expected,(before,end)
            assert end['queries_completed']-before['queries_completed']==expected,(before,end)
            if native is not None:assert count_native()-native==expected
            if result is None:result=data
            else:assert result==data
        print('Actual thematic batch benchmark',expected,'spatial SELECTs, median request ms',round(statistics.median(times),2))
        return result,times
    with server(root,'off',auto=False) as b:
        install(b,ordinary_path,ordinary)
        install(b,'/api/projects/auto-other-authority',diff_authority)
        install(b,heavy_path,heavy)
        independent_many,before_times=bench(b,8)
        start=stats(b,ordinary_path);native=count_native()
        independent=shared(b,ordinary_path)
        assert stats(b,ordinary_path)['queries_completed']-start['queries_completed']==2
        if native is not None:assert count_native()-native==2
        independent_wms=wms(b,ordinary_path)
        independent_leaf={id:call(b,ordinary_path+'/tiles/'+id+'/0/0/0.png?renderer=cpu')[1] for id in ('red','blue')}
        independent_zoom=shared(b,ordinary_path,same_zoom)
        independent_other_zoom=shared(b,ordinary_path,other_zoom)
        native=count_native()
        independent_root=call(b,root_uri)[1]
        if native is not None:assert count_native()-native==2
        independent_root_diff=call(b,root_different)[1]
        coarse_native=count_native('overview_polygons');independent_coarse=call(b,root_coarse)[1]
        if coarse_native is not None:assert count_native('overview_polygons')-coarse_native==2
        assert Image.open(io.BytesIO(independent_coarse)).convert('RGBA').getchannel('A').getbbox()
        independent_authority=shared(b,'/api/projects/auto-other-authority')
    with server(root,'off',auto=True) as b:
        assert stats(b,ordinary_path)['auto_batch'] is True
        batched_many,after_times=bench(b,1);assert batched_many==independent_many
        import statistics
        print('Eight thematic layers actual native spatial queries 8→1, median speedup',round(statistics.median(before_times)/statistics.median(after_times),2))
        start=stats(b,ordinary_path);native=count_native()
        assert shared(b,ordinary_path)==independent
        end=stats(b,ordinary_path)
        assert end['queries_started']-start['queries_started']==1 and end['batch_queries_completed']==1,(start,end)
        if native is not None:assert count_native()-native==1
        start=stats(b,ordinary_path);native=count_native()
        assert wms(b,ordinary_path)==independent_wms
        assert stats(b,ordinary_path)['queries_completed']-start['queries_completed']==1
        if native is not None:assert count_native()-native==1
        for id,expected in independent_leaf.items():
            assert call(b,ordinary_path+'/tiles/'+id+'/0/0/0.png?renderer=cpu')[1]==expected
        start=stats(b,ordinary_path);native=count_native()
        assert shared(b,ordinary_path,same_zoom)==independent_zoom
        assert stats(b,ordinary_path)['queries_completed']-start['queries_completed']==1
        if native is not None:assert count_native()-native==1
        start=stats(b,ordinary_path);native=count_native()
        assert shared(b,ordinary_path,other_zoom)==independent_other_zoom
        assert stats(b,ordinary_path)['queries_completed']-start['queries_completed']==2
        if native is not None:assert count_native()-native==2
        # Root registered configured layers: common native simplification
        # batches; different tolerance falls back to two exact SQL queries.
        start=obj(b,'/healthz')['postgis_query_cache'];native=count_native()
        assert call(b,root_uri)[1]==independent_root
        end=obj(b,'/healthz')['postgis_query_cache']
        assert end['queries_completed']-start['queries_completed']==1
        if native is not None:assert count_native()-native==1
        start=end;native=count_native()
        assert call(b,root_different)[1]==independent_root_diff
        assert obj(b,'/healthz')['postgis_query_cache']['queries_completed']-start['queries_completed']==2
        if native is not None:assert count_native()-native==2
        # Active coarse polygon threshold excludes batching; compare the
        # exact image with the same independent SQL/style path.
        start=obj(b,'/healthz')['postgis_query_cache'];coarse_native=count_native('overview_polygons')
        assert call(b,root_coarse)[1]==independent_coarse
        cstats=obj(b,'/healthz')['postgis_query_cache']
        assert cstats['queries_completed']-start['queries_completed']==2
        assert cstats['batch_queries_started']==start['batch_queries_started']
        if coarse_native is not None:assert count_native('overview_polygons')-coarse_native==2
        # Different separately registered authority cannot be combined, even
        # when the actual fixture uses the same DSN and physical table.
        p='/api/projects/auto-other-authority';native=count_native()
        assert shared(b,p)==independent_authority
        assert stats(b,p)['queries_completed']==2 and stats(b,p)['batch_queries_started']==0
        if native is not None:assert count_native()-native==2
        # Invalid sibling predicate never poisons valid layers: union falls
        # back and the existing explicit partial-preview diagnostic omits only
        # the invalid child. No raw membership can bypass catalog filtering.
        broken=copy.deepcopy(ordinary)
        broken['nodes'][0]['children'][1]['filter']=eq('unknown_column','x')
        broken_path='/api/projects/auto-broken'
        install(b,broken_path,broken)
        native=count_native()
        headers,partial=call(b,broken_path+'/composite/0/0/0.png','POST',
             {'layers':[{'id':'red'},{'id':'blue'}],'renderer':'cpu','recover_sources':True})
        assert headers.get('x-map-partial')=='true' and headers.get('x-map-diagnostic')
        color(partial,(-95,-25),(255,0,0,255));color(partial,(-15,-25),(0,0,0,0))
        bs=stats(b,broken_path)
        assert bs['batch_fallbacks']==1 and bs['queries_started']==3 and bs['queries_completed']==1,bs
        if native is not None:assert count_native()-native==1
        # Dense union budget fallback; both independent source reads still valid.
        p='/api/projects/dense-plain';assert shared(b,p)==raw_dense
        ds=stats(b,p);assert ds['queries_started']==3 and ds['queries_completed']==2 and ds['batch_fallbacks']==1,ds
        # Explicit groups remain supported while automatic grouping enabled.
        start=stats(b);native=count_native();assert shared(b)==after
        assert stats(b)['queries_completed']-start['queries_completed']==1
        if native is not None:assert count_native()-native==1
    with server(root,'read-write',auto=True) as b:
        start=stats(b,ordinary_path);assert shared(b,ordinary_path)==independent
        end=stats(b,ordinary_path)
        assert end['queries_completed']-start['queries_completed']==1 and end['entries']==2,end
        edited=[{'id':'red','style':{'point':[0,1,0,1],'radius':5}},{'id':'blue'}]
        start=end;green=shared(b,ordinary_path,edited)
        color(green,(-95,-25),(0,255,0,255))
        assert stats(b,ordinary_path)['queries_completed']==start['queries_completed']
        # Explicit fresh bypasses both reads and batching, preserving results.
        native=count_native();start=stats(b,ordinary_path)
        fresh=call(b,ordinary_path+'/composite/0/0/0.png','POST',{'layers':[{'id':'red'},{'id':'blue'}],
            'renderer':'cpu','recover_sources':True,'fresh':True})[1]
        assert fresh==independent
        assert stats(b,ordinary_path)['queries_completed']-start['queries_completed']==2
        if native is not None:assert count_native()-native==2
        # A filter revision still gets separate correct cached source identity.
        current=obj(b,ordinary_path);changed=copy.deepcopy(current['active'])
        changed['nodes'][0]['filter']=eq('enabled',False)
        obj(b,ordinary_path,'PUT',changed,current['revision'])
        start=stats(b,ordinary_path);updated=shared(b,ordinary_path)
        assert updated==after and stats(b,ordinary_path)['queries_completed']-start['queries_completed']==1
    with server(root,'read-write',manual=True,public=True,auto=True) as b:
        assert obj(b,'/healthz')['public_viewer'] is True
        assert obj(b,'/healthz')['postgis_query_cache']['auto_batch'] is False
        call(b,P+'/manual-query/validate','POST',{'source_alias':'source','sql':'SELECT * FROM map_tile_test.query_group'},want=403)
    print('MANUAL SQL-WHERE PASS: explicit private opt-in, disabled/public rejected, validated CTE typed predicate, hostile SQL blocked, no caller SQL execution or project mutation, native grouped rendering')
    print('QUERY GROUP PASS: native shared SQL, exact independent PNG/WMS, typed NULL/group predicates, source confinement, dense fallback, cache partitions and group filter invalidation')
    print('AUTOMATIC POSTGIS BATCH PASS: ordinary aliases and configured root, actual 2→1 SQL, common zoom/simplification, exact XYZ/WMS/PNG, dense fallback, authority/zoom/tolerance boundaries, style cache and fresh')
