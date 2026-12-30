"""Civilian historical style evidence from the actual regional Tula fixture.

The source is an OSM extract and (when enabled) real Copernicus DEM.
No historical geometry is reconstructed, no tactical artwork, no artificial
elevation/feature data, no remote hosted tile images.
"""
import hashlib,io,json,math,sys,time,urllib.parse,urllib.request
from collections import Counter
from pathlib import Path
from PIL import Image

base,out,dem_arg,wetland_file,actual_fields_file=sys.argv[1:]
assert dem_arg in ('yes','no')
dem=dem_arg=='yes'
out=Path(out);out.mkdir(parents=True,exist_ok=True)
wetland=json.loads(Path(wetland_file).read_text())
actual_fields=json.loads(Path(actual_fields_file).read_text())
assert actual_fields['waterways']['river']['named']>0
assert actual_fields['settlements']['city']['named']>0
assert actual_fields['actual_named_river']['name'] and actual_fields['actual_named_river']['length_m']>0
assert actual_fields['actual_named_road_candidates'], 'real named road bend fixture required'
assert isinstance(wetland['count'],int) and wetland['count']>=0
assert (wetland['center'] is None)==(wetland['count']==0)
O=20037508.342789244
center=(37.62,54.19)
cx=O*center[0]/180;cy=O*math.asinh(math.tan(math.radians(center[1])))/math.pi

from tegola_regional_gate import RegionalGate
gate=RegionalGate(base)
def request(path,body=None,method=None):
    if body is not None and path.startswith("/api/projects/") and path.count("/")==3:gate.invalidate(path)
    gate.before_render(path)
    raw=None if body is None else json.dumps(body).encode()
    req=urllib.request.Request(base+path,data=raw,method=method or ('GET' if raw is None else 'POST'),
                               headers={'Content-Type':'application/json'})
    with urllib.request.urlopen(req,timeout=180) as response:return response.read()
def js(path,body=None):return json.loads(request(path,body))
def prefix(key):return '/api/projects/'+key
def png(raw,size):
    im=Image.open(io.BytesIO(raw)).convert('RGBA')
    assert im.size==(size,size),im.size
    return im

root_layers=js('/layers');root={l['id']:l for l in root_layers}
catalog=js('/api/catalog')
health=js('/healthz');assert 'OpenStreetMap' in health['attribution']
if dem:
    assert 'Copernicus' in health['attribution']
    assert {'contours','index-contours'}<=root.keys()
else:
    assert not {'relief','hillshade','contours','index-contours','heights'} & root.keys()
orig='example-russian-topo';key='ci-soviet-civil'
listing=js('/api/projects')
assert 'soviet-civil' in {p['id'] for p in listing['presets']}
originals={p['id']:js(prefix(p['id']))['active'] for p in listing['projects']}
assert orig in originals and key not in originals
response=js(prefix(key),{'title':'Civilian historic topography','preset':'soviet-civil'})
assert response['applied'] and response['id']==key
draft=response['active'];nodes={n['id']:n for n in draft['nodes']}
assert [s['layer_id'] for s in draft['sources']]==[l['id'] for l in root_layers]
for id in root:
    f=nodes[id].get('filter')
    if id=='local-poi':
        assert f=={'op':'or','children':[{'op':'eq','column':'category','value':v} for v in ('bus_stop','tram_stop','stop_position','platform','grave_yard')]}
    elif id=='detail-points':assert f=={'op':'eq','column':'category','value':'survey_point'}
    elif id not in ('places','natural-areas','overview-natural-areas','other-areas','misc-lines'):assert f is None,id
extra={'preset-wetland-water':'water','preset-wetland-overview-water':'overview-water'}
place_extra={'preset-places-villages':{'town','village','hamlet'},'preset-places-localities':{'suburb','quarter','neighbourhood','locality','isolated_dwelling'}}
surface_extra={'preset-surface-orchard':'green','preset-surface-scrub':'forest','preset-surface-sand':'natural-areas'}
assert set(nodes)==set(root)|set(extra)|set(place_extra)|set(surface_extra)
for alias,parent in surface_extra.items():
    assert nodes[alias]['source_id']==parent and nodes[alias]['style']['hatch']['spacing']>0
    assert nodes[alias]['style'].get('label') is None
    assert nodes[alias]['min_zoom']>=nodes[parent]['min_zoom']
assert {c['value'] for c in nodes['places']['filter']['children']}==set.union(*place_extra.values())
assert all(c['op']=='ne' and c['column']=='category' for c in nodes['places']['filter']['children'])
for alias,classes in place_extra.items():
    n=nodes[alias];assert n['source_id']=='places' and n['filter']['op']=='or'
    assert {c['value'] for c in n['filter']['children']}==classes
    assert all(c['op']=='eq' and c['column']=='category' for c in n['filter']['children'])
    assert n['style']['label']['size']<nodes['places']['style']['label']['size']
assert nodes['preset-places-localities']['style']['label']['font_slant']=='italic'
assert nodes['places']['style']['label']['font_weight']=='bold'
# CI runs without licensed original files; verify that named fallback roles
# remain actual and do not masquerade as an official historical typeface.
installed={entry['face']['font_family'] for entry in js('/fonts') if entry.get('verified_release')}
def expect_role(alias,original,fallback):
    assert nodes[alias]['style']['label']['font_family']==(original if original in installed else fallback),(alias,original,fallback)
expect_role('places','historical_ch122','dejavu_sans_condensed')
expect_role('preset-places-villages','historical_t132','liberation_serif')
expect_role('streams','historical_bm431','liberation_serif')
if dem:expect_role('heights','historical_t132','liberation_serif')
order=list(nodes);assert order.index('preset-places-localities')<order.index('preset-places-villages')<order.index('places')
for alias in ('overview-streams','streams'):
    l=nodes[alias]['style']['label'];assert l['field']=='tags.name' and l['placement']=='line' and l['font_slant']=='italic' and l['line_layout']=='follow_curve'
    assert l['min_zoom'] <= (9 if alias.startswith('overview') else 13)
    width=nodes[alias]['style']['expressions']['width'];assert width['input']['field']=='category'
    widths={b['key']:b['value'] for b in width['branches']};assert widths['river']>widths['stream']>widths['ditch']
for alias in ('major-roads','secondary-roads','minor-roads'):
    assert nodes[alias]['style']['label']['line_layout']=='follow_curve',alias
assert nodes['water']['style']['label']['placement']=='polygon'
assert nodes['water']['style']['label'].get('line_layout','tangent')=='tangent'
for alias,source in extra.items():
    leaf=nodes[alias]
    assert leaf['source_id']==source and leaf['filter']=={'op':'eq','column':'category','value':'wetland'}
    assert leaf['min_zoom']==nodes[source]['min_zoom'] and leaf['max_zoom']==nodes[source]['max_zoom']
    assert leaf['style']['hatch']['angle']==0
    assert 'hatch' not in nodes[source]['style']
layers=js(prefix(key)+'/layers');new={l['id']:l for l in layers}
for id,old in root.items():
    for field in ('id','kind','source_id','table_id','min_zoom','max_zoom','min_scale_denominator','max_scale_denominator'):
        assert old.get(field)==new[id].get(field),(id,field)
    if 'style' in old and id.removeprefix('overview-') not in ('landuse','green','forest','natural-areas','other-areas'):assert old['style'].get('feature_zoom')==new[id]['style'].get('feature_zoom'),id
for alias,source in extra.items():
    assert new[alias]['source_id']==root[source]['source_id'] and new[alias]['table_id']==root[source]['table_id']
assert all(not new[id]['visible'] for id in ('relief','hillshade','hillshade-light') if id in new)
if dem:
    assert nodes['heights']['style']['label']['field']=='ELEV' and nodes['heights']['style']['label']['field_format']=='number'
    assert new['contours']['visible'] and new['index-contours']['visible']
    assert new['index-contours']['style']['width']>new['contours']['style']['width']
assert js(prefix(key)+'/healthz')['attribution']==health['attribution']
assert js('/api/catalog')==catalog

def wms_response(project,bbox,size,ids):
    params=dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',
                BBOX=','.join(map(str,bbox)),WIDTH=size,HEIGHT=size,LAYERS=','.join(ids),STYLES='',
                FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,
                PRIORITIES=','.join(map(str,range(len(ids)))),renderer='cpu')
    path=prefix(project)+'/wms?'+urllib.parse.urlencode(params)
    gate.before_render(path)
    return gate.request(path)
def wms(project,bbox,size,ids):return wms_response(project,bbox,size,ids)[1]
def bbox_at(x,y,metres_per_pixel,size):
    half=metres_per_pixel*size/2
    return [x-half,y-half,x+half,y+half]
def tile_at(z):
    n=2**z
    return int((center[0]+180)/360*n),int((1-math.asinh(math.tan(math.radians(center[1])))/math.pi)/2*n)
def visible(layers,z=None):
    return [l['id'] for l in layers if l['visible'] and l['opacity']>0 and
            (z is None or l['min_zoom']<=z<=l['max_zoom'])]

# A default preset must fit the current WMS and legacy composite layer budget
# at every native zoom, including the DEM + complete detail-symbol case.
for native in range(23):
    assert len(visible(layers,native))<=32,('default Soviet preset exceeds native layer budget',native,visible(layers,native))
before=js(prefix(orig)+'/layers')
evidence={'source_attribution':health['attribution'],'real_dem_available':dem,
          'wetland_actual_row_count':wetland['count'],'actual_database_fields':actual_fields,'requested_center_lonlat':center,'view_alignment':'nearest native tile corner, bounded to four spatial tiles',
          'note':'WMS nominal denominator uses 0.28 mm pixel in EPSG:3857; not local ground scale or certified historical sheet.',
          'views':[]}
def save(name,raw,size,**metadata):
    im=png(raw,size)
    file=out/(name+'.png');file.write_bytes(raw)
    evidence['views'].append({'file':file.name,'size':size,'sha256':hashlib.sha256(raw).hexdigest(),**metadata})
    return im
# Two matched nominal print-scale views plus larger detailed views. Region
# extent is limited by the actual checked PBF; do not generate missing terrain.
views=[('scale-50000',50000*.00028,320),('scale-100000',100000*.00028,224),
       ('z15',2*O/(2**15*256),512),('z16',2*O/(2**16*256),512)]
paged_wms_witnesses=0
for name,step,size in views:
    # Plan source zoom exactly as the renderer does, snap center to the
    # nearest native tile corner, and stay within the four spatial tile
    # budget. Otherwise small WMS may reduce native zoom under load.
    native_z=math.ceil(math.log2(2*O/(256*step))-1e-10)
    span=2*O/2**native_z
    ax=-O+round((cx+O)/span)*span
    ay=O-round((O-cy)/span)*span
    assert step*size/2<=span*(1+1e-10)
    bbox=bbox_at(ax,ay,step,size)
    hashes=[]
    for label,project,source in [('before',orig,before),('soviet-civil',key,layers)]:
        ids=visible(source,native_z) # WMS retains native zoom within the four-tile work budget
        assert 4*len(ids)<=128,('native WMS work budget',name,label,len(ids))
        gate.ensure(prefix(project))
        before_wms=gate.query_counts();start=time.perf_counter()
        headers,raw=wms_response(project,bbox,size,ids);cold_ms=(time.perf_counter()-start)*1000
        filled_wms=gate.query_counts()
        if headers.get('X-Map-WMS-Workers')=='1':
            start=time.perf_counter();warm_headers,warm=wms_response(project,bbox,size,ids);warm_ms=(time.perf_counter()-start)*1000
            assert warm==raw and gate.query_counts()==filled_wms and warm_headers.get('X-Map-WMS-Workers')=='1',(project,name,'warm paged WMS changed or performed SQL')
            assert filled_wms['direct']==before_wms['direct'],(project,name,'paged WMS direct SQL fallback')
            paged_wms_witnesses+=1
            print('TEGOLA_PAGED_WMS_EXACT_WARM_PASS',project,name,'workers',1,'cold_ms',round(cold_ms,2),'warm_ms',round(warm_ms,2),'cold source SQL',filled_wms['mvt']-before_wms['mvt'],'warm SQL0',flush=True)
        im=save(f'{label}-{name}',raw,size,project=project,bbox_3857=bbox,nominal_denominator=step/.00028,native_zoom=native_z,layers=ids)
        assert im.getchannel('A').getextrema()==(255,255),(label,name)
        hist=Counter(im.getdata())
        assert len(hist)>50 and max(hist.values())<size*size*.99,(label,name,'blank or near-empty image')
        hashes.append(hashlib.sha256(raw).hexdigest())
    assert hashes[0]!=hashes[1],name
    print('Actual matched historical view',name,size,'pixels')

assert paged_wms_witnesses>0,'actual regional WMS did not exercise bounded original page workers'
# Independent exact native WMS/XYZ check at a populated detailed tile.
z=15;x,y=tile_at(z);span=2*O/2**z
bbox=[-O+x*span,O-(y+1)*span,-O+(x+1)*span,O-y*span]
ids=visible(layers,z)
params=urllib.parse.urlencode(dict(layers=','.join(ids),renderer='cpu',priorities=','.join(map(str,range(len(ids)))),buffer=4))
actual=png(request(prefix(key)+f'/composite/{z}/{x}/{y}.png?'+params),256)
expected=png(wms(key,bbox,256,ids),256)
assert actual.tobytes()==expected.tobytes()
# At z20 compact detail symbols, localities and all tagged surfaces coexist.
# Retain the same native legacy GET/WMS oracle rather than silently relying
# on the more permissive POST preview path for an over-budget preset.
zz=20;xx,yy=tile_at(zz);unit=2*O/2**zz
high_bbox=[-O+xx*unit,O-(yy+1)*unit,-O+(xx+1)*unit,O-yy*unit]
high_ids=visible(layers,zz)
high_params=urllib.parse.urlencode(dict(layers=','.join(high_ids),renderer='cpu',priorities=','.join(map(str,range(len(high_ids)))),buffer=4))
high_raw=request(prefix(key)+f'/composite/{zz}/{xx}/{yy}.png?'+high_params)
assert png(high_raw,256).tobytes()==png(wms(key,high_bbox,256,high_ids),256).tobytes()
save('soviet-civil-z20-native',high_raw,256,project=key,bbox_3857=high_bbox,native_zoom=zz,layers=high_ids)
for layer in ('buildings','major-roads')+ (('contours',) if dem else ()):
    img=png(request(prefix(key)+f'/tiles/{layer}/{z}/{x}/{y}.png?renderer=cpu'),256)
    assert img.getchannel('A').getbbox(),(layer,'actual geometry')
# Read-only actual source evidence, with a second disposable project that
# changes only the river label. The same geometry/BBOX/zoom/paint is rendered
# both times, so pixel differences prove real label paint (not altered water).
control='ci-soviet-river-no-label'
c=js(prefix(control),{'title':'CI actual river label control','preset':'soviet-civil'})['active']
next(n for n in c['nodes'] if n['id']=='streams')['style'].pop('label')
response=json.loads(request(prefix(control),c,'PUT'));assert response['applied']
rx,ry=actual_fields['actual_named_river']['center'];z=14;span=2*O/2**z
ax=-O+round((rx+O)/span)*span;ay=O-round((O-ry)/span)*span
rb=[ax-span,ay-span,ax+span,ay+span];size=512
without=save('real-river-no-label',wms(control,rb,size,['streams']),size,actual_name=actual_fields['actual_named_river']['name'],bbox_3857=rb,native_zoom=z)
with_label=save('real-river-with-label',wms(key,rb,size,['streams']),size,actual_name=actual_fields['actual_named_river']['name'],bbox_3857=rb,native_zoom=z)
assert without.getchannel('A').getbbox() and with_label.getchannel('A').getbbox()
assert without.tobytes()!=with_label.tobytes(),'actual named river label must alter native pixels'
# Shared-overlay WMS and independent XYZ check on the two adjacent child
# tiles. The renderer's global anchor phase must remain independent of crop.
for lx,ly in [(round((ax+O)/span)-1,round((O-ay)/span)-1),(round((ax+O)/span),round((O-ay)/span)-1)]:
    b=[-O+lx*span,O-(ly+1)*span,-O+(lx+1)*span,O-ly*span]
    p=urllib.parse.urlencode(dict(layers='streams',renderer='cpu',priorities='0',buffer=4))
    xyz=png(request(prefix(key)+f'/composite/{z}/{lx}/{ly}.png?'+p),256)
    assert xyz.tobytes()==png(wms(key,b,256,['streams']),256).tobytes()
print('Actual named river label differs from identical no-label render; adjacent native parity OK')
# Stock per-glyph curve and an otherwise identical explicit tangent.
curve_key=key
tangent_key='ci-soviet-river-tangent';tangent=js(prefix(tangent_key),{'title':'CI actual tangent river text','preset':'soviet-civil'})['active']
tl=next(n for n in tangent['nodes'] if n['id']=='streams')['style']['label'];tl.pop('line_layout',None);tl.pop('max_turn_deg',None)
assert json.loads(request(prefix(tangent_key),tangent,'PUT'))['applied']
tangent_img=save('real-river-tangent',wms(tangent_key,rb,size,['streams']),size,actual_name=actual_fields['actual_named_river']['name'],bbox_3857=rb,native_zoom=z)
raw=wms(curve_key,rb,size,['streams']);curved=save('real-river-follow-curve',raw,size,actual_name=actual_fields['actual_named_river']['name'],bbox_3857=rb,native_zoom=z)
assert curved.getchannel('A').getbbox() and curved.tobytes()!=tangent_img.tobytes() and curved.tobytes()!=without.tobytes(),'actual shaped text must differ from tangent and no-label controls'
assert wms(curve_key,rb,size,['streams'])==raw,'warm actual curved WMS changed bytes'
# Expanded viewport uses the same native z and global phase, with no
# fabricated marker or geometry. Both crop and direct WMS must agree.
lx=round((ax+O)/span)-1;ly=round((O-ay)/span)-1;mx=lx//2*2;my=ly//2*2
meta_args=dict(layers='streams',renderer='cpu',priorities='0',buffer=4,span=2)
meta_url=prefix(curve_key)+f'/metatiles/{z}/{mx}/{my}.png?'+urllib.parse.urlencode(meta_args)
meta_raw=request(meta_url);meta=png(meta_raw,512);assert request(meta_url)==meta_raw
for dx in range(2):
    for dy in range(2):
        xx=mx+dx;yy=my+dy;b=[-O+xx*span,O-(yy+1)*span,-O+(xx+1)*span,O-yy*span]
        q=urllib.parse.urlencode(dict(layers='streams',renderer='cpu',priorities='0',buffer=4))
        xyz=png(request(prefix(curve_key)+f'/composite/{z}/{xx}/{yy}.png?'+q),256)
        assert xyz.tobytes()==png(wms(curve_key,b,256,['streams']),256).tobytes()
        assert xyz.tobytes()==meta.crop((dx*256,dy*256,(dx+1)*256,(dy+1)*256)).tobytes()
print('Actual carved path text: tangent/control differ, cold/warm WMS bytes stable, 4 adjacent XYZ/metatile crops exact')
# Real named road: isolate only its source ID (never synthesize geometry).
# The SQL probe uses observed bend at its midpoint and length for a stock
# z17 label. Try a finite set because a real sharp/short curve may reject
# whole text by design. Require at least one actual visible curved label.
road_keys=['ci-road-curve','ci-road-tangent','ci-road-no-label']
road_drafts=[js(prefix(k),{'title':k,'preset':'soviet-civil'})['active'] for k in road_keys]
road_nodes=[next(n for n in d['nodes'] if n['id']=='minor-roads') for d in road_drafts]
assert road_nodes[0]['style']['label']['line_layout']=='follow_curve'
road_nodes[1]['style']['label'].pop('line_layout',None);road_nodes[1]['style']['label'].pop('max_turn_deg',None)
road_nodes[2]['style'].pop('label')
for road in actual_fields['actual_named_road_candidates']:
    for k,d,n in zip(road_keys,road_drafts,road_nodes):
        n['filter']={'op':'eq','column':'id','value':road['id']}
        assert json.loads(request(prefix(k),d,'PUT'))['applied']
    xx,yy=road['center'];rz=17;step=2*O/2**rz
    ax=-O+round((xx+O)/step)*step;ay=O-round((O-yy)/step)*step
    box=[ax-step,ay-step,ax+step,ay+step]
    raws=[wms(k,box,512,['minor-roads']) for k in road_keys]
    imgs=[png(r,512) for r in raws]
    if not imgs[2].getchannel('A').getbbox() or imgs[0].tobytes()==imgs[2].tobytes() or imgs[0].tobytes()==imgs[1].tobytes():continue
    for name,r in zip(('real-road-follow-curve','real-road-tangent','real-road-no-label'),raws):
        save(name,r,512,actual_name=road['name'],source_id=road['id'],actual_bend_degrees=road['bend_deg'],bbox_3857=box,native_zoom=rz)
    assert wms(road_keys[0],box,512,['minor-roads'])==raws[0]
    # The stock curved path is crop-invariant under native XYZ/WMS.
    lx=round((ax+O)/step)-1;ly=round((O-ay)/step)-1
    for dx in range(2):
        for dy in range(2):
            x0=lx+dx;y0=ly+dy
            b0=[-O+x0*step,O-(y0+1)*step,-O+(x0+1)*step,O-y0*step]
            args=urllib.parse.urlencode(dict(layers='minor-roads',renderer='cpu',priorities='0',buffer=4))
            xyz=png(request(prefix(road_keys[0])+f'/composite/{rz}/{x0}/{y0}.png?'+args),256)
            assert xyz.tobytes()==png(wms(road_keys[0],b0,256,['minor-roads']),256).tobytes()
    print('Actual named road curved glyph pixels differ from tangent/no-label:',road['name'],road['bend_deg'])
    break
else:
    raise AssertionError('no visible real curved road label differed from tangent and no-label controls')


# Show only actual wetland hatch, or explicitly prove absence on the fixture.
if wetland['count']==0:
    raw=wms(key,bbox,256,['preset-wetland-water'])
    assert png(raw,256).getchannel('A').getbbox() is None
    evidence['wetland_evidence']='No wetland records in the imported fixture; hatch overlay is transparent. No invented wetlands.'
else:
    wx,wy=wetland['center'];wbbox=bbox_at(wx,wy,2*O/(2**17*256),256)
    raw=wms(key,wbbox,256,['preset-wetland-water'])
    im=save('actual-wetland-hatch',raw,256,project=key,bbox_3857=wbbox,layers=['preset-wetland-water'])
    assert im.getchannel('A').getbbox(),'actual wetland center did not render'
    assert len({p for p in im.getdata() if p[3]})>=2,'actual hatch must introduce visible paint'
    evidence['wetland_evidence']='Actual largest wetland representative point from imported polygon; horizontal blue hatch shown.'
(out/'soviet-style-evidence.json').write_text(json.dumps(evidence,indent=2))
assert {k:js(prefix(k))['active'] for k in originals}==originals
print('SOVIET CIVIL REAL PASS:',dem_arg,'DEM; 8 matched actual map PNGs, exact native parity, actual wetland count',wetland['count'],'and stored projects unchanged.')

gate.verify_no_direct()
