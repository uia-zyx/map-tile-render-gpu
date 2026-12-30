"""Actual public regional style coverage. Never synthesizes geometry or names."""
import collections,hashlib,io,json,math,sys,urllib.request,urllib.parse
from pathlib import Path
from PIL import Image

base,out,probe,*study=sys.argv[1:];out=Path(out);out.mkdir(parents=True,exist_ok=True)
profile=json.loads((Path(__file__).parent.parent/'presets/historical-civil-catalog.json').read_text())
actual=json.loads(Path(probe).read_text());O=20037508.342789244

from tegola_regional_gate import RegionalGate
gate=RegionalGate(base)
def req(path,body=None):
    if body is not None and path.startswith("/api/projects/") and path.count("/")==3:gate.invalidate(path)
    gate.before_render(path)
    data=None if body is None else json.dumps(body).encode()
    r=urllib.request.Request(base+path,data=data,method='GET' if data is None else 'POST',headers={'Content-Type':'application/json'})
    with urllib.request.urlopen(r,timeout=180) as f:return f.read()
def js(path,body=None):return json.loads(req(path,body))
def prefix(k):return '/api/projects/'+k if k else ''
def render(k,b,size,ids):
    args=dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,b)),WIDTH=size,HEIGHT=size,LAYERS=','.join(ids),STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,PRIORITIES=','.join(map(str,range(len(ids)))),renderer='cpu')
    return req(prefix(k)+'/wms?'+urllib.parse.urlencode(args))
def bbox(cx,cy,z):
    span=2*O/2**z;ax=-O+round((cx+O)/span)*span;ay=O-round((O-cy)/span)*span
    return [ax-span,ay-span,ax+span,ay+span]
def rgb(hex):return tuple(bytes.fromhex(hex))
def rgba(c):return tuple(round(x*255) for x in c)
def present(im,c):
    return sum(count for pixel,count in collections.Counter(im.getdata()).items() if pixel[3]>230 and all(abs(pixel[i]-c[i])<=1 for i in range(3)))
def save(name,raw,b,z,**extra):
    im=Image.open(io.BytesIO(raw)).convert('RGBA');assert im.size==(512,512)
    f=out/(name+'.png');f.write_bytes(raw)
    evidence['images'].append(dict(file=f.name,sha256=hashlib.sha256(raw).hexdigest(),bbox_3857=b,native_zoom=z,**extra));return im
root_layers=js('/layers');root={l['id']:l for l in root_layers};catalog=js('/api/catalog')
old={p['id']:js(prefix(p['id']))['active'] for p in js('/api/projects')['projects']}
key='ci-historical-catalog';assert key not in old
new=js(prefix(key),{'title':'Historical style actual coverage','preset':'soviet-civil'});assert new['applied']
draft=new['active'];nodes={n['id']:n for n in draft['nodes']};layers=js(prefix(key)+'/layers');new={l['id']:l for l in layers}
assert [s['layer_id'] for s in draft['sources']]==[l['id'] for l in root_layers]
expected=set();colors={};line_specs={}
for section in ('areas','lines','roads'):
    for group in profile[section]:
        id=group['layer'];keys=group.get('keys') or sum([r['keys'] for r in group.get('classes',group.get('passes',[]))],[])
        expected.update((id,k) for k in keys)
        assert id in new and new[id]['source_id']==root[id]['source_id']
        style=nodes[id]['style']
        if section=='areas':
            fill=style['feature_fill'];assert fill['field']=='category'
            colors[id]={k:rgb(c['color']) for c in group['classes'] for k in c['keys']}
            assert set(fill['categories'])==set(keys)
            for k,c in colors[id].items():assert rgba(fill['categories'][k])[:3]==c,(id,k)
            assert style['feature_zoom']['field']=='category'
            for c in group['classes']:
                for k in c['keys']:assert style['feature_zoom']['categories'][k]==[c['min_zoom'],22]
            if group['restricted']:assert nodes[id]['filter'] and new[id]['visible']
        elif section=='lines':
            passes=style['symbol_passes'];assert len(passes)==len(group['passes'])
            field='tags.admin_level' if id=='admin-boundaries' else 'category'
            for actual_pass,wanted in zip(passes,group['passes']):
                assert actual_pass['mode']=='any' and actual_pass['min_zoom']==wanted['min_zoom']
                assert {c['value'] for c in actual_pass['conditions']}==set(wanted['keys'])
                assert all(c['op']=='eq' and c['input']['field']==field for c in actual_pass['conditions'])
                assert abs(actual_pass['width']-wanted['width'])<1e-6 and actual_pass.get('dash')==wanted['dash']
            line_specs[id]=group
        else:
            assert rgba(style['stroke'])[:3]==rgb(group['color']) and style['road_attributes']
            assert abs(style['width']-group['width'])<1e-6
for p in profile['patterns']:
    alias='preset-surface-'+p['id'];node=nodes[alias];assert node['source_id']==p['layer'] and node['style']['hatch']['spacing']==p['spacing']
    assert node['min_zoom']>=p['min_zoom'] and node['style']['hatch']['angle']==p['angle']
    assert node['style']['fill']==[0,0,0,0] and node['style'].get('label') is None
counts={(l['layer'],l['category']):l['count'] for l in actual['counts']};assert set(counts)==expected
assert all(isinstance(n,int) and n>=0 for n in counts.values())
assert any(n>0 for n in counts.values());evidence=dict(source_attribution=js(prefix(key)+'/healthz')['attribution'],category_count=len(counts),categories_present=sum(n>0 for n in counts.values()),absent_categories=[{'layer':a,'category':b} for (a,b),v in counts.items() if not v],database_counts=actual['counts'],not_inferred=profile['not_inferred'],images=[])
# Actual representatives from the read-only indexed source. No sample is
# invented when absent or not suitable for a bounded small render.
for row in actual['samples']:
    id=row['layer'];category=row['category'];z=16
    z=max(z,new[id]['min_zoom'])
    rules=new[id]['style'].get('feature_zoom')
    if rules:z=max(z,rules['categories'].get(category,rules['default_range'])[0])
    if id in line_specs:
        matching=[p['min_zoom'] for p in line_specs[id]['passes'] if category in p['keys']]
        if matching:z=max(z,min(matching))
    assert z<=new[id]['max_zoom'],(id,category,z)
    b=bbox(*row['center'],z)
    raw=render(key,b,512,[id]);im=save('real-'+id,raw,b,z,layer=id,category=category)
    assert im.getchannel('A').getbbox(),(id,category,'actual source feature must paint')
    if id in colors:assert present(im,colors[id][category])>0,(id,category,'actual class color missing')
    if id.startswith('preset-surface-'):assert len({p for p in im.getdata() if p[3]})>=2,(id,'actual hatch')
# Full Tula study site is selected by an actual building covered by a named
# village polygon, not an arbitrary or synthetic location. Only this fixture
# has a known village sample; the small extracts may rightly have none.
if study:
    sites=json.loads(Path(study[0]).read_text());site=next(s for s in sites if s['class']=='rural')
    cx=O*site['lon']/180;cy=O*math.asinh(math.tan(math.radians(site['lat'])))/math.pi
    old_fill=rgba(root['rural-settlement']['style']['fill']);cream=rgba(new['rural-settlement']['style']['fill']);forest=rgba(new['forest']['style']['fill'])
    assert old_fill[1]>old_fill[0] and cream[0]>cream[1]>cream[2] and forest[1]>forest[0]
    assert sum(abs(a-b) for a,b in zip(cream[:3],forest[:3]))>45
    assert max(rgba(new['buildings']['style']['fill'])[:3])<51
    z=18;b=bbox(cx,cy,z)
    # The configured root is the original style authority, not a saved
    # project with an active managed generation. Clone it unmodified and
    # use the same verified cache lifecycle as the historical comparison.
    baseline='ci-historical-before';assert baseline not in old and baseline!=key
    baseline_prefix=gate.clone_configured(baseline,probe=(site['lon'],site['lat']))
    baseline_layers=js(baseline_prefix+'/layers')
    fields=('id','style','visible','min_zoom','max_zoom','source_id')
    assert [{f:l.get(f) for f in fields} for l in baseline_layers]==[{f:l.get(f) for f in fields} for l in root_layers], 'configured baseline paint or source changed'
    old_area=save('village-before-area',render(baseline,b,512,['rural-settlement']),b,z,actual_name=site['name'])
    new_area=save('village-cream-area',render(key,b,512,['rural-settlement']),b,z,actual_name=site['name'])
    assert present(old_area,old_fill[:3])>200 and present(new_area,cream[:3])>200
    assert present(new_area,old_fill[:3])==0
    wanted={'paper-background','landuse','rural-settlement','green','forest','water','buildings','minor-roads','secondary-roads','major-roads','paths','places','preset-places-villages','preset-places-localities'}
    for slug,source,label in [(baseline,baseline_layers,'before'),(key,layers,'cream')]:
        ids=[l['id'] for l in source if l['id'] in wanted and l['visible'] and l['min_zoom']<=z<=l['max_zoom']]
        im=save('village-'+label+'-map',render(slug,b,512,ids),b,z,actual_name=site['name'],layers=ids)
        assert im.getchannel('A').getextrema()==(255,255)
        dark=sum(1 for p in im.getdata() if max(p[:3])<55);assert dark>20
        if slug==key:assert present(im,cream[:3])>50
    evidence['village_contrast']={'actual_name':site['name'],'before_green':old_fill,'after_cream':cream,'actual_forest':forest,'black_footprints_verified':True}
assert js('/api/catalog')==catalog
assert {k:js(prefix(k))['active'] for k in old}==old
(out/'historical-catalog-evidence.json').write_text(json.dumps(evidence,indent=2,ensure_ascii=False))
print('HISTORICAL ACTUAL CATALOG PASS',len(counts),'class rules',evidence['categories_present'],'present in source; actual samples',len(actual['samples']),'and no existing project changed.')

gate.verify_no_direct()
