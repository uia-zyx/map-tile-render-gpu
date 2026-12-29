"""Aggregate native MVT 2.1: independent strict parser, real renderer parity,
actual process tracing and read-only duplicate PostGIS query accounting."""
import io,json,os,pathlib,shlex,subprocess,sys,tempfile,statistics
from urllib.request import Request,urlopen
from urllib.error import HTTPError
from PIL import Image
from metatile_http_smoke import Native,coordinates,xyz
ROOT=pathlib.Path(__file__).resolve().parents[1]
# Independent pre-existing strict MVT reader; testing only, never on request path.
ns={"__name__":"mvt_independent_test"}
exec((ROOT/'src/server/api/vector_mbtiles.py').read_text(),ns)
Z,X,Y=3,3,3
def name(id):return 'l_'+id.encode().hex()
def url(ids,z=Z,x=X,y=Y):return f'/mvt-composite/{z}/{x}/{y}.pbf?layers='+','.join(ids)
def rgba(data):return Image.open(io.BytesIO(data)).convert('RGBA')
def feature(kind,coords,props):
    if kind=='Point':coords=coordinates(Z,X,Y,*coords)
    elif kind=='LineString':coords=[coordinates(Z,X,Y,*p) for p in coords]
    elif kind=='Polygon':coords=[[coordinates(Z,X,Y,*p) for p in ring] for ring in coords]
    return {'type':'Feature','properties':props,'geometry':{'type':kind,'coordinates':coords}}
def collection(rows):return {'type':'FeatureCollection','features':rows}
def layer_names(data):
    names=[]
    for f,w,v in ns['proto'](data,128):
        assert f==3 and w==2
        fields=list(ns['proto'](v));names.append(next(x.decode() for k,t,x in fields if k==1))
        assert next(x for k,t,x in fields if k==15)==2
        assert next(x for k,t,x in fields if k==5)==4096
        for k,t,raw in fields:
            if k==2:assert all(a!=1 for a,_,_ in ns['proto'](raw,16)),'unexpected feature ID'
    return names
def trace_wrapper(binary,root,key):
    trace=root/(key+'.trace');wrapper=root/(key+'.sh')
    wrapper.write_text('#!/bin/sh\nexec strace -f --kill-on-exit -e trace=execve -o '+shlex.quote(str(trace))+' '+shlex.quote(str(binary))+'\n');wrapper.chmod(0o755)
    return wrapper,trace
def assert_no_child(binary,trace):
    execs=[line for line in trace.read_text().splitlines() if 'execve(' in line]
    assert len(execs)==1 and str(binary) in execs[0],execs
def local(binary,root):
    work=root/'local';work.mkdir()
    props={'name':'Park','rank':7,'active':True,'height':3.5,'secret':'never expose'}
    geometries={
      'parks':collection([feature('Polygon',[[(20,20),(120,20),(120,120),(20,120),(20,20)],[(45,45),(45,70),(70,70),(70,45),(45,45)]],props)]),
      'roads':collection([feature('LineString',[(-100,150),(356,150)],{'secret':'never expose','kind':'major'})]),
      'places':collection([feature('Point',(180,50),{'keep':True,'kind':'keep','secret':'never expose'}),feature('Point',(220,50),{'keep':False,'kind':'keep'}),feature('Point',(220,100),{'keep':True,'kind':'hide'})])}
    styles={
     'parks':{'fill':[0,1,0,1],'stroke':[0,0.2,0,1],'width':2,'generalize':False},
     'roads':{'stroke':[0,0,1,1],'width':4,'generalize':False},
     'places':{'point':[1,0,0,1],'radius':6,'generalize':False,'feature_filter':{'mode':'all','conditions':[{'input':{'kind':'field','field':'keep'},'op':'eq','value':True}]},'feature_zoom':{'field':'kind','default_range':[22,22],'categories':{'keep':[0,22]}}}}
    for ident,data in geometries.items():(work/(ident+'.geojson')).write_text(json.dumps(data))
    ids=list(geometries)
    layers=[{'id':i,'title':i,'kind':'geojson','path':i+'.geojson','style':styles[i]} for i in ids]
    layers+=[{'id':'advanced','title':'Advanced','kind':'geojson','path':'roads.geojson','style':{**styles['roads'],'dash':[8,4]}},{'id':'hidden','title':'Hidden','kind':'geojson','visible':False,'path':'roads.geojson','style':styles['roads']},{'id':'future','title':'Future','kind':'geojson','min_zoom':5,'path':'places.geojson','style':styles['places']}]
    (work/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers}))
    tracebin,trace=trace_wrapper(binary,root,'local-native-mvt')
    env={'MAP_MVT_ENABLE':'1','MAP_MVT_AGGREGATE_FIELDS_JSON':json.dumps({'global/parks':['name','rank','active','height'],'project/aggregate/parks':['name','rank','active','height']})}
    server=Native(tracebin,work,root/'local.log',work/'projects',env)
    try:
        assert server.json('/healthz')['style_features']['aggregate_vector_mvt'] is True
        status={l['id']:l for l in server.json('/layers')}
        assert all(status[i]['aggregate_mvt_eligible'] for i in ids) and not status['advanced']['aggregate_mvt_eligible']
        want=server.get(xyz(ids,Z,X,Y))[0]
        code,h,pbf,ms=server.call(url(ids));assert code==200 and h.get('content-type','').startswith('application/vnd.mapbox-vector-tile'),(code,pbf[:200])
        assert layer_names(pbf)==[name(i) for i in ids] and b'never expose' not in pbf
        fields={'name':'String','rank':'Number','active':'Boolean','height':'Number'}
        decoded={i:ns['decode'](pbf,name(i),fields if i=='parks' else {},Z,X,Y) for i in ids}
        assert decoded['parks']['features'][0]['properties']=={'name':'Park','rank':7,'active':True,'height':3.5}
        assert len(decoded['parks']['features'][0]['geometry']['coordinates'])==2
        assert len(decoded['places']['features'])==1 and decoded['places']['features'][0]['properties']=={}
        assert len(decoded['roads']['features'])==1 and decoded['roads']['features'][0]['properties']=={}
        assert ns['decode'](server.get(url(['future']))[0],name('future'),{},Z,X,Y)['features']==[]
        assert layer_names(server.get(url(['roads','parks']))[0])==[name('roads'),name('parks')]
        for bad in [['advanced'],['hidden'],['unknown'],['roads','roads'],['roads','advanced']]:assert server.call(url(bad))[0]>=400,bad
        # Scoped aggregate has the same feature and order contract.
        p='/api/projects/aggregate';server.json(p,{'title':'Aggregate','clone_configured':True},'POST')
        assert server.get(p+url(ids))[0]==pbf
        # Revision is a bounded opaque client refresh identity, never source authority.
        for suffix in ['&rev=1-'+'a'*64+'%3A1','&rev=server%3A9']:
            assert server.get(p+url(ids)+suffix)[0]==pbf
        for suffix in ['&rev=','&rev=%2Fetc%2Fpasswd','&rev='+'a'*129,'&rev=valid&rev=duplicate','&unknown=value']:
            assert server.call(p+url(ids)+suffix)[0]==400,suffix
        other='/api/projects/other';server.json(other,{'title':'Other project','clone_configured':True},'POST')
        isolated=server.get(other+url(ids))[0];assert b'Park' not in isolated and ns['decode'](isolated,name('parks'),fields,Z,X,Y)['features'][0]['properties']=={},'allowlist leaked across project scopes'
        timings=[]
        for _ in range(8):
            b,ms=server.get(url(ids));assert b==pbf;timings.append(ms)
        print('AGGREGATE_MVT_NATIVE_LOCAL_BYTES',len(pbf),'repeat_http_median_ms',round(statistics.median(timings),2))
    finally:server.close()
    assert_no_child(binary,trace)
    # Render the independently decoded tile, not the original geometry.
    decoded_work=root/'decode';decoded_work.mkdir()
    for i,data in decoded.items():(decoded_work/(i+'.geojson')).write_text(json.dumps(data))
    decoded_layers=[{'id':i,'title':i,'kind':'geojson','path':i+'.geojson','style':{k:v for k,v in styles[i].items() if k not in ('feature_filter','feature_zoom')}} for i in ids]
    (decoded_work/'config.json').write_text(json.dumps({'renderer':'cpu','layers':decoded_layers}))
    second=Native(binary,decoded_work,root/'decode.log')
    try:
        got=second.get(xyz(ids,Z,X,Y))[0]
        assert rgba(want).tobytes()==rgba(got).tobytes(),'aggregate MVT round-trip PNG differs for integer-aligned fixture'
        img=rgba(got);assert img.getpixel((90,45))[:3]==(0,255,0) and img.getpixel((55,55))[3]==0
        assert img.getpixel((100,150))[:3]==(0,0,255) and img.getpixel((180,50))[:3]==(255,0,0)
    finally:second.close()
    print('AGGREGATE_MVT_LOCAL_PASS: ready encoder, distinct named layers, clipping/hole, typed allowlist, no secret/IDs, saved filters/zoom, empty off-zoom, explicit unsupported rejection, exact native PNG pixels, no child process')
def pg(container,sql):
    return subprocess.check_output(['docker','exec',container,'psql','-XAt','-U','postgres','-d','map_test','-c',sql],text=True).strip()
def db_count(container):
    return int(pg(container,"SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query ILIKE '%ST_Intersects%'"))
def activate(server,p,draft,revision):
    req=Request(server.base+p,data=json.dumps(draft).encode(),method='PUT',headers={'Content-Type':'application/json','If-Match':'"'+revision+'"'})
    try:
        with urlopen(req,timeout=30) as r:return json.loads(r.read())
    except HTTPError as e:raise AssertionError((e.code,e.read()))
def postgis(binary,container,root):
    work=root/'postgis';work.mkdir()
    style={'stroke':[0.2,0.3,1,1],'width':4,'generalize':False}
    config={'renderer':'cpu','layers':[{'id':'roads','title':'Roads','kind':'postgis','style':style}],
      'catalog':{'sources':[{'id':'fixture','title':'Fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':'roads','schema':'map_tile_test','table':'aggregate_roads','geometry_column':'geom'}]}],
       'trees':[{'source_id':'fixture','table_id':'roads','nodes':[{'kind':'layer','layer_id':'roads','filter':{'op':'eq','column':'active','value':True}}]}]}}
    (work/'config.json').write_text(json.dumps(config))
    wrapper,trace=trace_wrapper(binary,root,'postgres-native-mvt')
    server=Native(wrapper,work,root/'pg.log',work/'projects',{'MAP_MVT_ENABLE':'1','MAP_TILE_TEST_POSTGIS_DSN':os.environ['MAP_TILE_TEST_POSTGIS_DSN'],'MAP_POSTGIS_QUERY_CACHE_MODE':'off','MAP_MVT_AGGREGATE_FIELDS_JSON':json.dumps({'project/shared/roads-a':['name','rank','active']})})
    try:
        p='/api/projects/shared';initial=server.json(p,{'title':'Shared source','clone_configured':False},'POST')
        ids=['roads-a','roads-b']
        draft={'title':'Shared source','sources':[{'kind':'configured','id':'shared','layer_id':'roads'}],
            'nodes':[{'kind':'layer','id':i,'title':i,'source_id':'shared','style':style,'visible':True,'opacity':1,'min_zoom':0,'max_zoom':22} for i in ids]}
        activate(server,p,draft,initial['revision'])
        before=db_count(container);health_before=server.json(p+'/healthz')['postgis_query_cache']['queries_started']
        data=server.get(p+url(ids)+'&rev=1-'+'a'*64+'%3A1')[0]
        after=db_count(container);health_after=server.json(p+'/healthz')['postgis_query_cache']['queries_started']
        assert after-before==1 and health_after-health_before==1,(before,after,health_before,health_after)
        assert layer_names(data)==[name(i) for i in ids]
        a=ns['decode'](data,name('roads-a'),{'name':'String','rank':'Number','active':'Boolean'},Z,X,Y)
        b=ns['decode'](data,name('roads-b'),{},Z,X,Y)
        assert len(a['features'])==len(b['features'])==1 and a['features'][0]['geometry']==b['features'][0]['geometry']
        assert a['features'][0]['properties']=={'name':'Included road','rank':7,'active':True} and b['features'][0]['properties']=={}
        assert b'Excluded road' not in data and b'never expose' not in data
        print('AGGREGATE_MVT_POSTGIS_PASS: two saved layers same authorized source/SQL filter, query cache off, exactly one actual ST_Intersects query, separate typed field policies')
    finally:server.close()
    assert_no_child(binary,trace)
if __name__=='__main__':
    with tempfile.TemporaryDirectory() as work:
        root=pathlib.Path(work);binary=pathlib.Path(sys.argv[1]).resolve();local(binary,root)
        if len(sys.argv)>2:postgis(binary,sys.argv[2],root)
