"""Native HTTP map checks; data provenance is supplied by the CI runner."""
import io,json,math,sys,urllib.error,urllib.parse,urllib.request
from pathlib import Path
from PIL import Image

base=sys.argv[1]
source=sys.argv[2]
sites=json.loads(sys.argv[3])
out=Path(sys.argv[4]);out.mkdir(parents=True,exist_ok=True)
assert source in ('tula','diagnostic-monaco')
def get(path):
    try:
        with urllib.request.urlopen(base+path,timeout=120) as r:
            return r.read()
    except urllib.error.HTTPError as error:
        print(path,error.code,error.read().decode(errors='replace')[:1000],flush=True)
        raise
def tile(z,lon,lat):
    n=2**z
    return int((lon+180)/360*n), int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
health=json.loads(get('/healthz'))
assert 'OpenStreetMap' in health['attribution']
assert ('OpenStreetMap France' if source=='tula' else 'Monaco fixture') in health['attribution']
layers={entry['id']:entry for entry in json.loads(get('/layers'))}
assert layers['buildings']['source_id']=='cfo'
assert layers['paper-background']['min_zoom']==10
assert layers['buildings']['style']['feature_fill']['field']=='tags.map:quarter_class'
assert not any(k in layers for k in ('relief','hillshade','contours','heights'))
for table in ('points','lines','areas','overview_points','overview_lines','overview_areas','mid_buildings'):
    metadata=json.loads(get('/api/catalog/cfo/'+table))
    assert metadata['srid']==3857
def png(path):
    image=Image.open(io.BytesIO(get(path))).convert('RGBA')
    assert image.size==(256,256)
    return image
def composite(z,x,y):
    visible=[k for k,v in layers.items() if v['visible'] and v['min_zoom']<=z<=v['max_zoom']]
    q=urllib.parse.urlencode(dict(layers=','.join(visible),renderer='cpu',priorities=','.join(map(str,range(len(visible)))),buffer=4))
    return png(f'/composite/{z}/{x}/{y}.png?'+q)
assert len(sites)==(2 if source=='tula' else 1)
for index,site in enumerate(sites):
    lon,lat=site['lon'],site['lat']
    z=15 if index==0 else 16
    x,y=tile(z,lon,lat)
    building=png(f'/tiles/buildings/{z}/{x}/{y}.png?renderer=cpu')
    assert building.getchannel('A').getbbox(),site
    paper=png(f'/tiles/paper-background/{z}/{x}/{y}.png?renderer=cpu')
    assert paper.getextrema()==((255,255),)*4
    full=composite(z,x,y)
    assert full.getchannel('A').getextrema()==(255,255)
    assert full.getchannel('R').getextrema()[0]<240
    full.save(out/f'{source}-map-{index}-z{z}.png')
    building.save(out/f'{source}-building-classes-{index}-z{z}.png')
    print(site['name'],z,'native map PASS')
if source=='tula':
    # Individual routes identify any remaining over-budget source, then the
    # actual shared composite checks the bigger 1200px label query halo.
    lon,lat=sites[0]['lon'],sites[0]['lat']
    x,y=tile(9,lon,lat)
    active=[k for k,v in layers.items() if v['visible'] and v['min_zoom']<=9<=v['max_zoom']]
    assert all(k.startswith('overview-') or k=='paper-color' for k in active),active
    counts={}
    for k in active:
        image=png(f'/tiles/{k}/9/{x}/{y}.png?renderer=cpu')
        counts[k]=image.getchannel('A').getbbox() is not None
    print('z9 independent layers:',counts,flush=True)
    for k in ('overview-major-roads','overview-places','overview-forest'):
        assert counts.get(k),k
    for z in (5,7,9,10,11,12,13,14):
        x,y=tile(z,lon,lat)
        if 12<=z<=14:
            assert layers['mid-buildings']['min_zoom']==12 and layers['mid-buildings']['max_zoom']==14
            assert layers['buildings']['min_zoom']==15
            assert layers['mid-buildings']['style']['feature_fill']==layers['buildings']['style']['feature_fill']
            grouped=png(f'/tiles/mid-buildings/{z}/{x}/{y}.png?renderer=cpu')
            assert grouped.getchannel('A').getbbox(),z
            grouped.save(out/f'tula-class-grouped-buildings-z{z}.png')
        result=composite(z,x,y)
        assert result.getchannel('A').getextrema()==(255,255),z
        assert any(a and max(r,g,b)-min(r,g,b)>8 for r,g,b,a in result.getdata()),z
        result.save(out/f'tula-overview-z{z}.png')
        print('Tula composite z',z,'PASS',flush=True)
print(source,'native CPU PNG, paper, class palette and catalogue PASS')
