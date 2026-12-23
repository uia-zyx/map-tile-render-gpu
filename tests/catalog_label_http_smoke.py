"""Actual HTTP labels + catalog surface smoke; no production DB."""
import json, math, sys, urllib.parse, urllib.request, urllib.error
base=sys.argv[1].rstrip('/')
def request(path):
    with urllib.request.urlopen(base+path,timeout=60) as response:return response.read()
health=json.loads(request('/healthz'));assert health['style_features']['labels'] and health['style_features']['dash']
layers=json.loads(request('/layers'));points=next(l for l in layers if l['id']=='points')
style=points['style'];assert style['label']['field']=='name'
assert points['geometry_type']=='Point' and points['feature_count']==5 and points['geometry_parts']=={'points':5,'lines':0,'polygons':0}
assert next(l for l in layers if l['id']=='buildings')['geometry_type']=='Polygon'
assert next(l for l in layers if l['id']=='roads')['geometry_type']=='LineString'
z=14;n=2**z;lon=37.6-580*.0000145;lat=55.75-400*.00000898
x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
url=f'/tiles/points/{z}/{x}/{y}.png?renderer=cpu'
labeled=request(url)
unlabeled=request(url+'&style='+urllib.parse.quote(json.dumps({**style,'label':None})))
assert labeled.startswith(b'\x89PNG') and unlabeled.startswith(b'\x89PNG') and labeled!=unlabeled
catalog=json.loads(request('/api/catalog'));assert 'sources' in catalog and 'trees' in catalog
try:request('/api/catalog/nonexistent/nonexistent');raise AssertionError('unknown source allowed')
except urllib.error.HTTPError as e:assert e.code==404
assert b'/api/catalog' in request('/docs')
print('Actual labels toggle PNG change, catalog allowlist/no data, documentation PASS')
