"""Render matched, real geographic views for the new neutral palettes.

Only called after the regional direct CI has imported a checksummed Tula PBF.
No synthetic geometry, external tile service, browser mock or post-painting.
"""
import hashlib,io,json,math,sys,urllib.parse,urllib.request
from collections import Counter
from pathlib import Path
from PIL import Image

base,out=sys.argv[1:]
out=Path(out);out.mkdir(parents=True,exist_ok=True)
O=20037508.342789244
center=(37.62,54.19)
NEW=('city-light','city-night')
OLD='example-osm-overview'

from tegola_regional_gate import RegionalGate
gate=RegionalGate(base)
def request(path,body=None):
    if body is not None and path.startswith("/api/projects/") and path.count("/")==3:gate.invalidate(path)
    gate.before_render(path)
    raw=None if body is None else json.dumps(body).encode()
    req=urllib.request.Request(base+path,data=raw,method='GET' if raw is None else 'POST',
                               headers={'Content-Type':'application/json'})
    with urllib.request.urlopen(req,timeout=180) as response:return response.read()
def js(path,body=None):return json.loads(request(path,body))
def prefix(key):return '/api/projects/'+key
def png(raw,size):
    image=Image.open(io.BytesIO(raw)).convert('RGBA')
    assert image.size==(size,size),image.size
    return image

root=js('/layers')
source_fields=('id','kind','source_id','table_id','min_zoom','max_zoom','min_scale_denominator','max_scale_denominator')
def source_signature(layers):return [tuple(x.get(k) for k in source_fields) for x in layers]
base_signature=source_signature(root)
catalog=js('/api/catalog')
projects=js('/api/projects')
assert set(NEW)<={p['id'] for p in projects['presets']}
originals={p['id']:js(prefix(p['id']))['active'] for p in projects['projects']}
assert OLD in originals
health=js('/healthz');assert 'OpenStreetMap' in health['attribution']
keys={'before':OLD}
for style in NEW:
    key='ci-'+style
    assert key not in originals
    created=js(prefix(key),{'title':style,'preset':style})
    assert created['applied'] and created['id']==key
    draft=created['active']
    assert [s['layer_id'] for s in draft['sources']]==[l['id'] for l in root]
    assert all(n.get('filter') is None for n in draft['nodes'])
    layers=js(prefix(key)+'/layers')
    assert source_signature(layers)==base_signature
    assert js(prefix(key)+'/healthz')['attribution']==health['attribution']
    # Preserve the source-derived feature zoom configuration exactly.
    root_by={l['id']:l for l in root};by={l['id']:l for l in layers}
    for l in layers:
        if 'style' in l:assert l['style'].get('feature_zoom')==root_by[l['id']]['style'].get('feature_zoom'),l['id']
    for id in ('relief','hillshade','contours','index-contours','heights','misc-lines','local-poi'):
        if id in by:assert not by[id]['visible'],id
    assert by['paper-color']['style']['fill']==by['paper-background']['style']['fill']
    widths=[by[n]['style']['width'] for n in ('major-roads','secondary-roads','minor-roads','paths')]
    assert all(a>b for a,b in zip(widths,widths[1:]))
    for id in ('buildings','landuse'):assert 'feature_fill' not in by[id]['style']
    for id in ('major-roads','secondary-roads','minor-roads'):
        s=by[id]['style'];assert 'spatial_mask' not in s and s['line_options']['width_stops']
    keys[style]=key
assert js('/api/catalog')==catalog,"operator catalog changed"
assert {k:js(prefix(k))['active'] for k in originals}==originals,"stored existing projects were altered"

def visible_at(layers,z):
    return [l['id'] for l in layers if l['visible'] and l['min_zoom']<=z<=l['max_zoom'] and l['opacity']>0]

def wms(key,bounds,size,ids):
    params=dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',
        BBOX=','.join(map(str,bounds)),WIDTH=size,HEIGHT=size,LAYERS=','.join(ids),STYLES='',
        FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,
        PRIORITIES=','.join(map(str,range(len(ids)))),renderer='cpu')
    return request(prefix(key)+'/wms?'+urllib.parse.urlencode(params))
def tile_at(z):
    n=2**z
    return int((center[0]+180)/360*n),int((1-math.asinh(math.tan(math.radians(center[1])))/math.pi)/2*n)

cx=O*center[0]/180
cy=O*math.asinh(math.tan(math.radians(center[1])))/math.pi
evidence={'source':'Actual checksummed Tula regional PBF imported by direct CI; OpenStreetMap contributors ODbL 1.0',
          'requested_center_lonlat':center,'view_alignment':'exact 2x2 native tile square; no small-WMS downsampling','views':[]}
all_layers={name:js(prefix(key)+'/layers') for name,key in keys.items()}
for z,size in ((14,512),(15,512),(16,512)):
    # Exact 2x2 native tile square around the nearest tile corner. Keeping
    # four spatial tiles prevents the small-WMS budget from downsampling
    # detail and silently hiding features gated to the intended zoom.
    span=2*O/2**z
    ax=-O+round((cx+O)/span)*span
    ay=O-round((O-cy)/span)*span
    bbox=[ax-span,ay-span,ax+span,ay+span]
    rendered={}
    for name,key in keys.items():
        ids=visible_at(all_layers[name],z)
        assert 4*len(ids)<=128,('native WMS work budget',z,name,len(ids))
        raw=wms(key,bbox,size,ids)
        im=png(raw,size)
        assert im.getchannel('A').getextrema()==(255,255),(z,name,'paper must cover view')
        hist=Counter(im.getdata())
        assert len(hist)>50 and max(hist.values())<size*size*.99,(z,name,'blank or near-empty image')
        file=out/f'{name}-tula-z{z}.png'
        file.write_bytes(raw) # preserve actual PNG from server, no redrawing or resampling
        rendered[name]=hashlib.sha256(raw).hexdigest()
        evidence['views'].append({'file':file.name,'project':key,'z':z,'size':size,'bbox_3857':bbox,
                                   'layers':ids,'sha256':rendered[name],'unique_rgba':len(hist)})
    assert len(set(rendered.values()))==3,(z,'presets rendered identically')
    print(f'Matched actual Tula PNGs: z{z}, {size}px, {len(keys)} original styles')
# Strict native tile/WMS equivalence and visible real geometric source at the
# central tile, independent of the larger WMS comparison images.
z=15;x,y=tile_at(z);span=2*O/2**z
bbox=[-O+x*span,O-(y+1)*span,-O+(x+1)*span,O-y*span]
for name in NEW:
    key=keys[name];ids=visible_at(all_layers[name],z)
    params=urllib.parse.urlencode(dict(layers=','.join(ids),renderer='cpu',
        priorities=','.join(map(str,range(len(ids)))),buffer=4))
    actual=png(request(prefix(key)+f'/composite/{z}/{x}/{y}.png?'+params),256)
    expected=png(wms(key,bbox,256,ids),256)
    assert actual.tobytes()==expected.tobytes(),(name,'native WMS/XYZ parity')
    for layer in ('buildings','major-roads'):
        im=png(request(prefix(key)+f'/tiles/{layer}/{z}/{x}/{y}.png?renderer=cpu'),256)
        assert im.getchannel('A').getbbox(),(name,layer,'actual geometry required')
(out/'city-styles-evidence.json').write_text(json.dumps(evidence,indent=2))
assert {k:js(prefix(k))['active'] for k in originals}==originals
print('CITY STYLES REAL PASS: 9 matched geographic WMS PNGs, native parity, source/binding/scale preservation and existing saved projects unchanged.')

gate.verify_no_direct()
