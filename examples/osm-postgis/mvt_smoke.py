"""Actual PostGIS geometry-only MVT under inherited project filters.
Run with disposable example renderer MAP_MVT_ENABLE=1.
"""
import json,math,sys,uuid,urllib.request
base=sys.argv[1].rstrip('/')
def request(url,data=None,method=None):
    req=urllib.request.Request(base+url,data=json.dumps(data).encode() if data is not None else None,headers={'Content-Type':'application/json'} if data is not None else {},method=method)
    with urllib.request.urlopen(req,timeout=100) as r:return r.headers,r.read()
assert json.loads(request('/healthz')[1])['style_features']['vector_mvt']
prefix='/api/projects/mvt-smoke-'+uuid.uuid4().hex[:8]
assert json.loads(request(prefix,{'title':'Geometry-only PostGIS smoke','clone_configured':False})[1])['applied']
style={'generalize':False,'fill':[0.6,0.3,0.1,1],'stroke':[0,0,0,0],'width':0,'point':[0,0,0,0],'radius':0}
draft={'title':'Geometry-only PostGIS smoke','sources':[{'kind':'catalog','id':'areas-source','source_id':'monaco','table_id':'areas'}],
       'nodes':[{'kind':'group','id':'group','title':'Building filter','filter':{'op':'eq','column':'kind','value':'building'},'children':[{'kind':'layer','id':'basic','title':'Basic buildings','source_id':'areas-source','filter':{'op':'ne','column':'kind','value':'water'},'visible':True,'style':style}]}]}
assert json.loads(request(prefix,draft,'PUT')[1])['applied']
assert json.loads(request(prefix+'/layers')[1])[0]['mvt_eligible']
z=15;n=2**z;lon,lat=7.4245,43.7384
x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
url=prefix+f'/mvt/basic/{z}/{x}/{y}.pbf'
h,raw=request(url);assert raw and h['Content-Type']=='application/vnd.mapbox-vector-tile'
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
assert (1,b'data') in layer and (15,2) in layer and (5,4096) in layer
features=[dict(fields(v)) for t,v in layer if t==2]
assert features and all(set(f)=={3,4} and f[3]==3 for f in features)
draft['nodes'][0]['children'][0]['filter']={'op':'eq','column':'kind','value':'unmatched-ci-mvt-kind'}
assert json.loads(request(prefix,draft,'PUT')[1])['applied']
assert request(url)[1]==b''
print('Actual PostGIS inherited group+leaf filter MVT: polygon geometry only, no properties/IDs, empty after conflicting saved filter; count',len(features))
