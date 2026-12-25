#!/usr/bin/env python3
"""Actual native PNG palette/aggregation fixture. Synthetic diagnostic data, not real regional evidence."""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.parse,urllib.request
from PIL import Image
repo=pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0,str(repo/'tests/fixtures/regional'))
from prepare_osm import quarter_tags
from materialize_preset import flattened,load
binary=pathlib.Path(sys.argv[1]).resolve()
nodes={n['id']:n for n in flattened(load('russian-topo')['nodes'])}
style=json.loads(json.dumps(nodes['buildings']['style']))
# Measure exact fill topology without antialiased boundary strokes; the
# real regional smoke uses the original outlined Russian preset unchanged.
style['width']=0
land_style=nodes['landuse']['style']
road_style=nodes['major-roads']['style']
rural_style=nodes['rural-settlement']['style']
z=12;n=2**z;origin=20037508.342789244
x=int((7.4245+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(43.7384)))/math.pi)/2*n)
meters=2*origin/n/256
west=-origin+x*256*meters;north=origin-y*256*meters
def point(px,py):
    mx=west+px*meters;my=north-py*meters
    return [mx/origin*180,math.degrees(math.atan(math.sinh(my*math.pi/origin)))]
def rect(px,py,w,h,tags,kind='building',cat='yes'):
    geom={'type':'Polygon','coordinates':[[point(px,py),point(px+w,py),point(px+w,py+h),point(px,py+h),point(px,py)]]}
    return {'type':'Feature','properties':{'kind':kind,'category':cat,'tags':quarter_tags(tags,kind,cat,geom)},'geometry':geom}
def write(path,features):
    path.write_text(json.dumps({'type':'FeatureCollection','features':features}),encoding='utf-8')
classes=[('noncombustible',{'building:fireproof':'yes'}),('urban_type',{'place':'town'}),
         ('rural',{'place':'village'}),('unknown',{'fireproof':'yes','building:fireproof':'no','building:material':'stone'})]
features=[]
for i,(category,tags) in enumerate(classes):
    py=20+i*25
    for px in (20.1,26.1):
        f=rect(px,py+.1,4,4,tags);assert f['properties']['tags']['map:quarter_class']==category
        features.append(f)
# Different source classes with identical black ink must still never become a merged group.
features.extend((rect(80.1,20.1,4,4,classes[0][1]),rect(86.1,20.1,4,4,classes[1][1]),
                 rect(92.1,20.1,4,4,classes[1][1])))
# Same-class closure spanning a native tile seam, and a competing class seam.
features.extend((rect(250.1,150.1,4,4,classes[2][1]),rect(256.1,150.1,4,4,classes[2][1]),
                 rect(250.1,180.1,4,4,classes[0][1]),rect(256.1,180.1,4,4,classes[1][1])))
quarters=[rect(120+i*25,40,18,18,tags,'landuse','residential') for i,(_,tags) in enumerate(classes)]
quarters.append(rect(120,80,18,18,{},'landuse','farmland'))
quarters.append(rect(248,40,26,18,classes[0][1],'landuse','residential'))
rural=[rect(20,120,28,20,{'place':'village'},'place','village'),rect(124,46,8,7,{'place':'village'},'place','village')]
features.append(rect(30.1,126.1,4,4,{'place':'village'}))
road=[{'type':'Feature','properties':{'kind':'road','category':'primary','tags':{'highway':'primary'}},'geometry':{'type':'LineString','coordinates':[point(110,49.5),point(285,49.5)]}}]
def layer(id,path,s,min_zoom,max_zoom):
    return {'id':id,'kind':'geojson','title':id,'path':path,'style':s,'min_zoom':min_zoom,'max_zoom':max_zoom}
def png(base,id,zz,xx,yy,override=None):
    query={'renderer':'cpu'}
    if override is not None:query['style']=json.dumps(override,separators=(',',':'))
    with urllib.request.urlopen(f'{base}/tiles/{id}/{zz}/{xx}/{yy}.png?'+urllib.parse.urlencode(query),timeout=90) as r:
        return Image.open(io.BytesIO(r.read())).convert('RGBA')
def expected(c):
    return tuple(round(v*255) for v in c)
def same_color(px,color):
    assert max(abs(a-b) for a,b in zip(px,expected(color)))<=1,(px,color)
with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d)
    write(root/'buildings.geojson',features);write(root/'quarters.geojson',quarters)
    write(root/'rural.geojson',rural);write(root/'road.geojson',road)
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[
        layer('buildings','buildings.geojson',style,12,22),layer('landuse','quarters.geojson',land_style,5,22),layer('rural-settlement','rural.geojson',rural_style,10,22),layer('road','road.geojson',road_style,5,22)]}))
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    base=f'http://127.0.0.1:{port}'
    env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') and 'OPENAI' not in k}
    env.update(MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_AI_ENABLE='0',MAP_CONFIG=str(root/'config.json'))
    proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for i in range(160):
            if proc.poll() is not None:raise AssertionError('renderer exited')
            try:
                with urllib.request.urlopen(base+'/healthz',timeout=2) as r:assert json.load(r)['status']=='ok'
                break
            except OSError:time.sleep(.2)
        else:raise AssertionError('startup timeout')
        image=png(base,'buildings',z,x,y)
        raw_style=json.loads(json.dumps(style));raw_style['building_aggregation']['separate_feature_fill']=False
        raw=png(base,'buildings',z,x,y,raw_style)
        for i,(category,_) in enumerate(classes):
            py=22+i*25;color=style['feature_fill']['categories'][category]
            same_color(raw.getpixel((22,py)),color)
            # Same-class cells fill the two-pixel gap, but opt-out leaves it empty.
            same_color(image.getpixel((25,py)),color)
            assert raw.getpixel((25,py))[3]==0
        # The mixed neighbor is a barrier: even nearby same-class footprints
        # are not allowed to bridge the differently classified building.
        assert image.getpixel((85,22))[3]==0
        assert image.crop((78,18,98,27)).tobytes()==raw.crop((78,18,98,27)).tobytes()
        same_color(image.getpixel((82,22)),style['feature_fill']['categories']['noncombustible'])
        same_color(image.getpixel((88,22)),style['feature_fill']['categories']['urban_type'])
        right=png(base,'buildings',z,x+1,y)
        same_color(image.getpixel((255,152)),style['feature_fill']['categories']['rural'])
        same_color(right.getpixel((0,152)),style['feature_fill']['categories']['rural'])
        assert image.getpixel((255,182))[3]==0
        same_color(right.getpixel((1,182)),style['feature_fill']['categories']['urban_type'])
        raw_right=png(base,'buildings',z,x+1,y,raw_style)
        assert image.crop((247,178,256,187)).tobytes()==raw.crop((247,178,256,187)).tobytes()
        assert right.crop((0,178,9,187)).tobytes()==raw_right.crop((0,178,9,187)).tobytes()
        # z13 is below the fixed 1:95k denominator threshold: exact gap remains.
        detailed=png(base,'buildings',z+1,x*2,y*2)
        assert detailed.getpixel((50,44))[3]==0
        area=png(base,'landuse',z,x,y)
        for i,(category,_) in enumerate(classes):
            same_color(area.getpixel((129+i*25,49)),land_style['feature_fill']['categories'][category])
        assert area.getpixel((129,89))[3]==0,'farmland remains off on the white-paper scales'
        # Exact same Russian road style: white core only in the two proven
        # urban fill classes, including both sides of the world-pixel seam.
        masked=png(base,'road',z,x,y);masked_right=png(base,'road',z,x+1,y)
        unmasked_style=json.loads(json.dumps(road_style));unmasked_style.pop('spatial_mask')
        plain=png(base,'road',z,x,y,unmasked_style);plain_right=png(base,'road',z,x+1,y,unmasked_style)
        for img,raw,p in ((masked,plain,(135,49)),(masked,plain,(154,49)),(masked,plain,(255,49)),(masked_right,plain_right,(0,49))):
            assert min(img.getpixel(p)[:3])>=245 and img.getpixel(p)[3]>=240,(img.getpixel(p),p)
            assert img.getpixel(p)!=raw.getpixel(p),p
        for img,raw,p in ((masked,plain,(115,49)),(masked,plain,(129,49)),(masked,plain,(179,49)),(masked,plain,(204,49)),(masked_right,plain_right,(24,49))):
            assert img.getpixel(p)==raw.getpixel(p),p
        rural_png=png(base,'rural-settlement',z,x,y)
        same_color(rural_png.getpixel((34,130)),rural_style['fill'])
        assert rural_png.getpixel((60,130))[3]==0
        # An actual combined tile retains black footprints alongside separately colored quarter polygons.
        query=urllib.parse.urlencode(dict(layers='landuse,rural-settlement,buildings',renderer='cpu',buffer=4,priorities='0,1,2'))
        with urllib.request.urlopen(f'{base}/composite/{z}/{x}/{y}.png?'+query,timeout=90) as r:
            combined=Image.open(io.BytesIO(r.read())).convert('RGBA')
        for point,reference in (((25,22),image),((135,49),area),((129,49),rural_png),((32,128),image),((40,130),rural_png)):
            assert max(abs(a-b) for a,b in zip(combined.getpixel(point),reference.getpixel(point)))<=1
        if out:=os.getenv('MAP_QUARTER_EVIDENCE'):
            p=pathlib.Path(out);p.mkdir(parents=True,exist_ok=True)
            image.save(p/'synthetic-classes-z12.png');raw.save(p/'synthetic-classes-unaggregated-z12.png')
            area.save(p/'synthetic-quarters-z12.png');combined.save(p/'synthetic-combined-z12.png')
            masked.save(p/'synthetic-white-road-proven-quarters-left.png');masked_right.save(p/'synthetic-white-road-proven-quarters-right.png');rural_png.save(p/'synthetic-rural-polygon-z12.png')
        print('Actual native PNG synthetic quarter palette: 4 quarter colors, black footprints, opt-in same-class closure, mixed classes/seams/scale/farmland gate PASS')
    finally:
        proc.terminate()
        try:proc.wait(timeout=10)
        except subprocess.TimeoutExpired:proc.kill();proc.wait()
