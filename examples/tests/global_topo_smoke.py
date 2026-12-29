"""Original Swiss-inspired and USGS-inspired profiles on real Tula data.

The fixture is geographically Russian, not Swiss or American. This test checks
source confinement, actual available terrain/vegetation/roads and matched
before/after image differences, not national-series certification.
"""
import hashlib,io,json,math,sys,urllib.parse,urllib.request,urllib.error
from collections import Counter
from pathlib import Path
from PIL import Image

base,out,dem_arg,wetland_file=sys.argv[1:]
assert dem_arg in ('yes','no')
dem=dem_arg=='yes';out=Path(out);out.mkdir(parents=True,exist_ok=True)
wetland=json.loads(Path(wetland_file).read_text())
assert isinstance(wetland['count'],int) and wetland['count']>=0
assert (wetland['center'] is None)==(wetland['count']==0)
O=20037508.342789244;center=(37.62,54.19)
cx=O*center[0]/180;cy=O*math.asinh(math.tan(math.radians(center[1])))/math.pi

from tegola_regional_gate import RegionalGate
gate=RegionalGate(base)
def request(path,body=None):
    if body is not None and path.startswith("/api/projects/") and path.count("/")==3:gate.invalidate(path)
    gate.before_render(path)
    raw=None if body is None else json.dumps(body).encode()
    req=urllib.request.Request(base+path,data=raw,method='GET' if raw is None else 'POST',
                               headers={'Content-Type':'application/json'})
    try:
        with urllib.request.urlopen(req,timeout=180) as response:return response.read()
    except urllib.error.HTTPError as error:
        raise AssertionError((path,error.code,error.read()[:512])) from error
def js(path,body=None):return json.loads(request(path,body))
def prefix(key):return '/api/projects/'+key
def png(raw,size):
    im=Image.open(io.BytesIO(raw)).convert('RGBA');assert im.size==(size,size),im.size
    return im

root_layers=js('/layers');root={l['id']:l for l in root_layers}
catalog=js('/api/catalog');health=js('/healthz');assert 'OpenStreetMap' in health['attribution']
if dem:
    assert 'Copernicus' in health['attribution'] and {'contours','index-contours','hillshade-light'}<=root.keys()
else:
    assert not {'relief','hillshade','contours','index-contours','heights'} & root.keys()
listing=js('/api/projects')
assert {'swiss-topo','us-topo'}<={p['id'] for p in listing['presets']}
originals={p['id']:js(prefix(p['id']))['active'] for p in listing['projects']}
profiles={'swiss-topo':'example-european-topo','us-topo':'example-usgs-civil'}
layers={}
for p,old_project in profiles.items():
    key='ci-'+p
    assert old_project in originals and key not in originals
    response=js(prefix(key),{'title':p,'preset':p})
    assert response['applied'] and response['id']==key
    draft=response['active'];nodes={n['id']:n for n in draft['nodes']}
    assert [s['layer_id'] for s in draft['sources']]==[l['id'] for l in root_layers]
    assert all(nodes[id].get('filter') is None for id in root)
    extra={'preset-wetland-water':'water','preset-wetland-overview-water':'overview-water'}
    assert set(nodes)==set(root)|set(extra)
    for alias,source in extra.items():
        leaf=nodes[alias]
        assert leaf['source_id']==source and leaf['filter']=={'op':'eq','column':'category','value':'wetland'}
        assert leaf['min_zoom']==nodes[source]['min_zoom'] and leaf['max_zoom']==nodes[source]['max_zoom']
        assert 'hatch' not in nodes[source]['style']
    actual=js(prefix(key)+'/layers');new={l['id']:l for l in actual}
    for id,old in root.items():
        for field in ('id','kind','source_id','table_id','min_zoom','max_zoom','min_scale_denominator','max_scale_denominator'):
            assert old.get(field)==new[id].get(field),(id,field)
        if 'style' in old:assert old['style'].get('feature_zoom')==new[id]['style'].get('feature_zoom'),id
    for alias,source in extra.items():
        assert new[alias]['source_id']==root[source]['source_id'] and new[alias]['table_id']==root[source]['table_id']
    assert not new['relief']['visible'] if 'relief' in new else True
    if dem:
        assert new['contours']['visible'] and new['index-contours']['visible']
        assert new['index-contours']['style']['width']>new['contours']['style']['width']
        assert new['hillshade-light']['visible']==(p=='swiss-topo')
        assert new['hillshade']['visible']==(p=='swiss-topo')
        if p=='swiss-topo':
            for id in ('hillshade','hillshade-light'):
                assert nodes[id]['hillshade']['mode']=='regular' and nodes[id]['hillshade']['azimuth']==315
    assert (new['minor-roads']['style'].get('casing') is not None)==(p=='swiss-topo'),(p,new['minor-roads']['style'])
    for id in ('major-roads','secondary-roads','minor-roads','streams'):
        assert new[id]['style']['label']['line_layout']=='follow_curve',(p,id)
    assert new['forest']['style'].get('pattern') is not None if p=='swiss-topo' else new['forest']['style'].get('pattern') is None
    assert new['places']['style']['label']['font_family']==('dejavu_sans_condensed' if p=='swiss-topo' else 'liberation_sans')
    assert new['places']['style']['symbol']['shape']==('circle' if p=='swiss-topo' else 'square')
    # Custom railway/path rhythm must never coexist with legacy dash fields.
    for id in ('railways','paths'):
        style=new[id]['style']
        assert style.get('dash') is None
        pattern=style['line_options']['dash_pattern']['segments']
        expected=([6,3] if p=='swiss-topo' else [3,3,1,3]) if id=='railways' else ([3.5,2] if p=='swiss-topo' else [1.4,2.4])
        assert pattern==expected,(p,id,pattern)
    assert js(prefix(key)+'/healthz')['attribution']==health['attribution']
    layers[p]=actual
    layers[old_project]=js(prefix(old_project)+'/layers')
assert js('/api/catalog')==catalog

def wms(project,bbox,size,ids):
    params=dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',
        BBOX=','.join(map(str,bbox)),WIDTH=size,HEIGHT=size,LAYERS=','.join(ids),STYLES='',
        FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,
        PRIORITIES=','.join(map(str,range(len(ids)))),renderer='cpu')
    return request(prefix(project)+'/wms?'+urllib.parse.urlencode(params))
def visible(ls,z):
    return [l['id'] for l in ls if l['visible'] and l['opacity']>0 and l['min_zoom']<=z<=l['max_zoom']]
def bbox_at(x,y,step,size):
    half=step*size/2;return [x-half,y-half,x+half,y+half]
def tile_at(z):
    n=2**z
    return int((center[0]+180)/360*n),int((1-math.asinh(math.tan(math.radians(center[1])))/math.pi)/2*n)

evidence={'geography':'Tula, Russia; real checksummed OSM fixture, not US/Swiss geography',
 'source_attribution':health['attribution'],'real_dem_available':dem,
 'wetland_actual_row_count':wetland['count'],'requested_center_lonlat':center,
 'view_alignment':'exact 2x2 native tile square, no downsampling',
 'note':'Elevation is unchanged in meters; no national scale certification or US-survey features invented.',
 'views':[]}
def save(name,raw,size,**metadata):
    im=png(raw,size);file=out/(name+'.png');file.write_bytes(raw)
    evidence['views'].append({'file':file.name,'size':size,'sha256':hashlib.sha256(raw).hexdigest(),**metadata})
    return im

for z in (14,16):
    size=512;span=2*O/2**z
    ax=-O+round((cx+O)/span)*span;ay=O-round((O-cy)/span)*span
    bbox=[ax-span,ay-span,ax+span,ay+span];new_hashes=[]
    for p,old in profiles.items():
        hashes=[]
        for variant,project,ls in [('before',old,layers[old]),('after','ci-'+p,layers[p])]:
            ids=visible(ls,z)
            assert 4*len(ids)<=128,('native WMS work budget',z,project,len(ids))
            raw=wms(project,bbox,size,ids)
            im=save(f'{p}-{variant}-z{z}',raw,size,project=project,bbox_3857=bbox,native_zoom=z,layers=ids)
            assert im.getchannel('A').getextrema()==(255,255),(p,variant,z)
            hist=Counter(im.getdata())
            assert len(hist)>50 and max(hist.values())<size*size*.99,(p,variant,z,'near-empty')
            hashes.append(hashlib.sha256(raw).hexdigest())
        assert hashes[0]!=hashes[1],(p,z);new_hashes.append(hashes[1])
    assert len(set(new_hashes))==2
    print('Actual Swiss/US matched regional views z',z,'512x512')

# Actual independent rendered tile and WMS/XYZ exact parity; no fabricated relief.
z=15;x,y=tile_at(z);span=2*O/2**z
bbox=[-O+x*span,O-(y+1)*span,-O+(x+1)*span,O-y*span]
for p in profiles:
    key='ci-'+p;ids=visible(layers[p],z)
    params=urllib.parse.urlencode(dict(layers=','.join(ids),renderer='cpu',priorities=','.join(map(str,range(len(ids)))),buffer=4))
    actual=png(request(prefix(key)+f'/composite/{z}/{x}/{y}.png?'+params),256)
    assert actual.tobytes()==png(wms(key,bbox,256,ids),256).tobytes()
    for layer in ('buildings','major-roads')+(('contours',) if dem else ()):
        img=png(request(prefix(key)+f'/tiles/{layer}/{z}/{x}/{y}.png?renderer=cpu'),256)
        assert img.getchannel('A').getbbox(),(layer,'actual geometry')
    if wetland['count']==0:
        assert png(wms(key,bbox,256,['preset-wetland-water']),256).getchannel('A').getbbox() is None
    else:
        wbbox=bbox_at(*wetland['center'],2*O/(2**17*256),256)
        im=save(p+'-actual-wetland',wms(key,wbbox,256,['preset-wetland-water']),256,project=key,bbox_3857=wbbox,layers=['preset-wetland-water'])
        assert im.getchannel('A').getbbox()
        assert len({px for px in im.getdata() if px[3]})>=2
assert {k:js(prefix(k))['active'] for k in originals}==originals
(out/'global-topo-evidence.json').write_text(json.dumps(evidence,indent=2))
print('GLOBAL TOPO REAL PASS: distinct Swiss-inspired and USGS-inspired profiles, 8 matched actual PNGs, exact native parity, actual wetland data, DEM',dem_arg,'and existing projects unchanged')

gate.verify_no_direct()
