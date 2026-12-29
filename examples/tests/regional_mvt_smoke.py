"""Actual PostGIS geometry-only MVT under inherited project filters.
Run with disposable example renderer MAP_MVT_ENABLE=1.
"""
import gzip,json,math,sys,uuid,urllib.parse,urllib.request
from tegola_regional_gate import RegionalGate
base=sys.argv[1].rstrip('/')
def request(url,data=None,method=None):
    req=urllib.request.Request(base+url,data=json.dumps(data).encode() if data is not None else None,headers={'Content-Type':'application/json'} if data is not None else {},method=method)
    with urllib.request.urlopen(req,timeout=100) as r:return r.headers,r.read()
assert json.loads(request('/healthz')[1])['style_features']['vector_mvt']
prefix='/api/projects/mvt-smoke-'+uuid.uuid4().hex[:8]
assert json.loads(request(prefix,{'title':'Geometry-only PostGIS smoke','clone_configured':False})[1])['applied']
style={'generalize':False,'fill':[0.6,0.3,0.1,1],'stroke':[0,0,0,0],'width':0,'point':[0,0,0,0],'radius':0}
draft={'title':'Geometry-only PostGIS smoke','sources':[{'kind':'catalog','id':'areas-source','source_id':'regional','table_id':'areas'}],
       'nodes':[{'kind':'group','id':'group','title':'Building filter','filter':{'op':'eq','column':'kind','value':'building'},'children':[{'kind':'layer','id':'basic','title':'Basic buildings','source_id':'areas-source','filter':{'op':'ne','column':'kind','value':'water'},'visible':True,'style':style}]}]}
assert json.loads(request(prefix,draft,'PUT')[1])['applied']
assert json.loads(request(prefix+'/layers')[1])[0]['mvt_eligible']
z=15;n=2**z;lon,lat=37.62,54.19
x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
gate=RegionalGate(base)
def tile(allow_empty=False):
    status=gate.ensure(prefix,allow_empty=allow_empty);q=urllib.parse.urlencode({'map':status['map'],'rev':status['style_revision']})
    h,raw=request(prefix+f'/tegola/tiles/{z}/{x}/{y}.pbf?'+q)
    assert h.get_content_type()=='application/vnd.mapbox-vector-tile'
    return gzip.decompress(raw) if h.get('Content-Encoding')=='gzip' else raw
raw=tile();assert raw
# Independent wire check: no PostGIS properties/IDs and polygons only.
def var(b,i):
    v=s=0
    while True:
        t=b[i];i+=1;v|=(t&127)<<s;s+=7
        if t<128:return v,i
def fields(b):
    i=0
    while i<len(b):
        tag,i=var(b,i);w=tag&7
        if w==0:v,i=var(b,i)
        elif w==2:l,i=var(b,i);v=b[i:i+l];i+=l
        else:raise AssertionError((tag,w))
        yield tag>>3,v
    assert i==len(b)
layers=list(fields(raw));assert len(layers)==1 and layers[0][0]==3
layer=list(fields(layers[0][1]));assert all(t in [1,2,5,15] for t,v in layer)
assert any(t==1 and v.startswith(b'l_') for t,v in layer) and (15,2) in layer and (5,4096) in layer
features=[dict(fields(v)) for t,v in layer if t==2]
assert features and all(set(f)=={3,4} and f[3]==3 for f in features)
# Independent read-only PostGIS membership oracle for the real selected
# predicate and exact MVT clip/quantization. No compiler SQL reused.
generation=gate.db("SELECT manifest->>'generation' FROM region_control.active")
assert len(generation)==16 and all(c in '0123456789abcdef' for c in generation)
table='"map_region_'+generation+'"."planet_osm_polygon"'
expected=int(gate.db(f"SELECT count(*) FROM {table} AS t WHERE t.kind='building' AND t.kind<>'water' AND t.way && ST_TileEnvelope({z},{x},{y},margin=>0.25) AND ST_AsMVTGeom(t.way,ST_TileEnvelope({z},{x},{y}),4096,1024,true) IS NOT NULL"))
assert expected==len(features)>0,(expected,len(features),'actual selected MVT geometry membership differs from independent SQL')

draft['nodes'][0]['children'][0]['filter']={'op':'eq','column':'kind','value':'unmatched-ci-mvt-kind'}
assert json.loads(request(prefix,draft,'PUT')[1])['applied']
gate.invalidate(prefix);empty=tile(allow_empty=True)
assert all(t!=2 for kind,body in fields(empty) if kind==3 for t,_ in fields(body))
print('Actual active Tegola inherited group+leaf filter MVT: polygon geometry only, no properties/IDs, empty after conflicting saved filter; count',len(features))

gate.verify_no_direct()
