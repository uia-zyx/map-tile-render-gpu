"""Actual HTTP pixel-change regressions for optional civil symbol styles."""
import math,json,sys,urllib.parse,urllib.request
base=sys.argv[1].rstrip('/')
def request(url):
 with urllib.request.urlopen(base+url,timeout=60) as response:return response.read()
health=json.loads(request('/healthz'));assert all(health['style_features'][key] for key in ('casing','symbol','hatch'))
layers={layer['id']:layer['style'] for layer in json.loads(request('/layers'))}
def xyz(lon,lat,z=14):
 n=2**z
 return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
def check(layer,lon,lat,field,value):
 x,y=xyz(lon,lat);path=f'/tiles/{layer}/14/{x}/{y}.png?renderer=cpu'
 style=layers[layer];assert style[field] is not None
 before=request(path)
 after=request(path+'&style='+urllib.parse.quote(json.dumps({**style,field:value})))
 assert before.startswith(b'\x89PNG') and after.startswith(b'\x89PNG') and before!=after,(layer,field)
 if health['gpu_available']:
  a=request(path.replace('cpu','gpu'));b=request(path.replace('cpu','gpu')+'&style='+urllib.parse.quote(json.dumps({**style,field:value})))
  assert a!=b and a.startswith(b'\x89PNG') and b.startswith(b'\x89PNG')
check('forest',37.6-900*.0000145,55.75+470*.00000898,'hatch',None)
check('roads',37.6,55.75,'casing',None)
check('points',37.6-580*.0000145,55.75-400*.00000898,'symbol',{'shape':'square','anchor':'center'})
print('Civil symbols actual PNG style changes: hatch, casing, point anchor PASS')
