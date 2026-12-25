"""Native HTTP map checks; data provenance is supplied by the CI runner."""
import io,json,math,sys,urllib.error,urllib.parse,urllib.request
from pathlib import Path
from PIL import Image

base=sys.argv[1]
source=sys.argv[2]
sites=json.loads(sys.argv[3])
study=json.loads(sys.argv[5]) if len(sys.argv)>5 else []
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
assert set(tuple(c) for c in layers['buildings']['style']['feature_fill']['categories'].values())=={(0,0,0,1)}
assert layers['landuse']['max_zoom']==22 and layers['landuse']['style']['feature_fill']['categories']['unknown']==[1,1,1,1]
assert layers['rural-settlement']['style']['fill']==layers['landuse']['style']['feature_fill']['categories']['rural']
for l in layers.values():
    if label:=l['style'].get('label'):assert label['halo']==[1,1,1,1] and label['halo_width']>=1.75
assert not any(k in layers for k in ('relief','hillshade','contours','heights'))
for table in ('points','lines','areas','overview_points','overview_lines','overview_areas','mid_buildings'):
    metadata=json.loads(get('/api/catalog/cfo/'+table))
    assert metadata['srid']==3857
def png(path):
    image=Image.open(io.BytesIO(get(path))).convert('RGBA')
    assert image.size==(256,256)
    return image
def visible_at(z):return [k for k,v in layers.items() if v['visible'] and v['min_zoom']<=z<=v['max_zoom']]
def composite(z,x,y):
    visible=visible_at(z)
    q=urllib.parse.urlencode(dict(layers=','.join(visible),renderer='cpu',priorities=','.join(map(str,range(len(visible)))),buffer=4))
    return png(f'/composite/{z}/{x}/{y}.png?'+q)
def same_wms(z,x,y,expected):
    visible=visible_at(z);origin=20037508.342789244;span=2*origin/2**z
    bbox=[-origin+x*span,origin-(y+1)*span,-origin+(x+1)*span,origin-y*span]
    query=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS=','.join(visible),STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,PRIORITIES=','.join(map(str,range(len(visible)))),renderer='cpu'))
    assert png('/wms?'+query).tobytes()==expected.tobytes()
    print('Exact single server composite XYZ/WMS RGBA parity at z'+str(z),flush=True)
def mosaic(z,lon,lat,radius=1):
    cx,cy=tile(z,lon,lat)
    side=2*radius+1
    image=Image.new('RGBA',(side*256,side*256))
    for j in range(side):
        for i in range(side):
            # Each source image is the final server-composited PNG, never a
            # stack of per-layer/client images. Mosaic is evidence only.
            image.paste(composite(z,cx-radius+i,cy-radius+j),(i*256,j*256))
    return image
def exact_pixels(image,color,tolerance=2):
    return sum(1 for p in image.getdata() if all(abs(a-b)<=tolerance for a,b in zip(p,color)))
def quarter_on_white(cls):
    r,g,b,a=layers['landuse']['style']['feature_fill']['categories'][cls]
    return (round((r*a+1-a)*255),round((g*a+1-a)*255),round((b*a+1-a)*255),255)
assert len(sites)==(2 if source=='tula' else 1)
for index,site in enumerate(sites):
    lon,lat=site['lon'],site['lat']
    z=15 if index==0 else 16
    x,y=tile(z,lon,lat)
    building=png(f'/tiles/buildings/{z}/{x}/{y}.png?renderer=cpu')
    assert building.getchannel('A').getbbox(),site
    assert any(a==255 and max(r,g,b)<=1 for r,g,b,a in building.getdata()),site
    assert all(max(r,g,b)<=1 for r,g,b,a in building.getdata() if a==255),site
    paper=png(f'/tiles/paper-background/{z}/{x}/{y}.png?renderer=cpu')
    assert paper.getextrema()==((255,255),)*4
    full=composite(z,x,y)
    assert full.getchannel('A').getextrema()==(255,255)
    assert full.getchannel('R').getextrema()[0]<240
    same_wms(z,x,y,full)
    full.save(out/f'{source}-map-{index}-z{z}.png')
    building.save(out/f'{source}-black-buildings-{index}-z{z}.png')
    print(site['name'],z,'native map PASS')
if source=='tula':
    # Whole urban center evidence: every constituent tile is a server PNG.
    mosaic(15,sites[0]['lon'],sites[0]['lat']).save(out/'tula-city-composite-mosaic-z15.png')
    # Actual explicit rural polygon and known urban quarter/road crossings.
    # No synthetic geometry is substituted when a material class is absent.
    assert any(site['class']=='rural' for site in study)
    assert any(site['class'] in ('noncombustible','urban_type') for site in study)
    for site in study:
        zz=18;xx,yy=tile(zz,site['lon'],site['lat']);cls=site['class']
        full=composite(zz,xx,yy)
        same_wms(zz,xx,yy,full)
        suffix='quarter' if site['layer']=='landuse' else 'combined'
        full.save(out/f'tula-real-{cls}-{suffix}-z{zz}.png')
        if cls=='rural':
            im=png(f'/tiles/rural-settlement/{zz}/{xx}/{yy}.png?renderer=cpu')
            expected=tuple(round(v*255) for v in layers['rural-settlement']['style']['fill'])
            assert exact_pixels(im,expected)>0,site
            green_count=exact_pixels(full,expected)
            black_count=exact_pixels(full,(0,0,0,255))
            assert green_count>0 and black_count>0,(site,green_count,black_count)
            print('Actual rural composite: green pixels',green_count,'black footprint ink pixels',black_count,flush=True)
            im.save(out/'tula-real-rural-area-z18.png')
            wide=mosaic(18,site['lon'],site['lat'])
            assert exact_pixels(wide,expected)>0 and exact_pixels(wide,(0,0,0,255))>0
            wide.save(out/'tula-real-rural-composite-mosaic-z18.png')
        elif site['layer']=='landuse':
            # Real orange class may exist without a matching road crossing.
            # Show only actual fill and conserved black footprints.
            target=quarter_on_white(cls)
            wide=mosaic(18,site['lon'],site['lat'])
            count=exact_pixels(wide,target,3)
            assert count>0 and exact_pixels(wide,(0,0,0,255))>0,(site,count)
            wide.save(out/f'tula-real-{cls}-quarter-composite-mosaic-z18.png')
            print('Actual orange material-majority quarter visible in composite:',count,'pixels',flush=True)
        else:
            layer=site['layer'];style=layers[layer]['style'];assert style['spatial_mask']['sources'][0]['filter']['field']=='tags.map:quarter_class'
            assert style['spatial_mask']['sources'][1]['layer_id']=='rural-settlement' and style['spatial_mask']['sources'][1]['operation']=='exclude'
            path=f'/tiles/{layer}/{zz}/{xx}/{yy}.png?'
            masked=png(path+'renderer=cpu')
            override=dict(style);override.pop('spatial_mask')
            plain=png(path+urllib.parse.urlencode(dict(renderer='cpu',style=json.dumps(override))))
            quarters=png(f'/tiles/landuse/{zz}/{xx}/{yy}.png?renderer=cpu')
            target=tuple(round(v*255) for v in layers['landuse']['style']['feature_fill']['categories'][cls])
            count=sum(1 for m,p,q in zip(masked.getdata(),plain.getdata(),quarters.getdata())
                      if m!=p and min(m[:3])>=235 and m[3]>=220 and all(abs(a-b)<=3 for a,b in zip(q,target)))
            assert count>0,(site,count)
            masked.save(out/f'tula-real-{cls}-white-roads-z18.png')
            quarters.save(out/f'tula-real-{cls}-quarter-z18.png')
            print('Actual white road core pixels over proven colored quarter:',cls,count,flush=True)
            wide=mosaic(17,site['lon'],site['lat'])
            assert exact_pixels(wide,quarter_on_white(cls),3)>0 and exact_pixels(wide,(0,0,0,255))>0
            wide.save(out/f'tula-real-{cls}-road-composite-mosaic-z17.png')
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
            assert all(max(r,g,b)<=1 for r,g,b,a in grouped.getdata() if a==255),z
            grouped.save(out/f'tula-black-grouped-buildings-z{z}.png')
        result=composite(z,x,y)
        assert result.getchannel('A').getextrema()==(255,255),z
        assert any(a and max(r,g,b)-min(r,g,b)>8 for r,g,b,a in result.getdata()),z
        result.save(out/f'tula-overview-z{z}.png')
        print('Tula composite z',z,'PASS',flush=True)
print(source,'native CPU PNG, paper, class palette and catalogue PASS')
