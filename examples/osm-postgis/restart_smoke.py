"""Verify actual persisted projects and a byte-identical composite after restart."""
import hashlib
import json
import math
from pathlib import Path
import sys
import urllib.parse
import urllib.request

base, phase, state_path = sys.argv[1:4]
assert phase in ('before', 'after')
base = base.rstrip('/')
def get(path):
    with urllib.request.urlopen(base + path, timeout=120) as response:
        return response.read()
projects = json.loads(get('/api/projects'))['projects']
ids = sorted(p['id'] for p in projects)
assert all('example-'+name in ids for name in
           ['russian-topo','osm-overview','usgs-civil','european-topo'])
custom = [i for i in ids if i.startswith('metadata-smoke-')]
assert custom, ids
z=15; n=2**z; lon,lat=7.4245,43.7384
x=int((lon+180)/360*n); y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
url=f'/composite/{z}/{x}/{y}.png?'+urllib.parse.urlencode(
    dict(layers='relief,buildings',priorities='0,1',buffer=4,renderer='cpu'))
data=get(url)
assert data.startswith(b'\x89PNG\r\n\x1a\n')
state={'projects':ids,'tile_sha256':hashlib.sha256(data).hexdigest(),
       'active_custom':{i:json.loads(get('/api/projects/'+i))['active'] for i in custom}}
path=Path(state_path)
if phase == 'before':
    path.write_text(json.dumps(state,sort_keys=True))
else:
    assert state==json.loads(path.read_text()), 'renderer restart changed project or tile'
    print('Actual Monaco renderer restart preserves all projects, custom filters and PNG bytes PASS')
