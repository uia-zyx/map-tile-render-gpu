"""Actual CPU composite/XYZ/WMS/ZIP conditional color, hidden sources, buffers and exclusions."""
import contextlib, io, json, math, os, pathlib, socket, subprocess, sys, tempfile, time
import urllib.error, urllib.request, urllib.parse, zipfile
from PIL import Image

binary=pathlib.Path(sys.argv[1]).resolve()
z=18;n=2**z;x=n//2-1;y=n//2;half=20037508.342789244
def coord(px,py):
    return [(x+px/256)/n*360-180, math.degrees(math.atan(math.sinh(math.pi*(1-2*(y+py/256)/n))))]
def feat(typ,coordinates,category):
    return {'type':'Feature','properties':{'category':category},'geometry':{'type':typ,'coordinates':coordinates}}
def poly(a,b,c,d,category):
    return feat('Polygon',[[coord(i,j) for i,j in [(a,b),(c,b),(c,d),(a,d),(a,b)]]],category)
def line(a,b,c,d):
    return feat('LineString',[coord(a,b),coord(c,d)],'primary')
def write(root,id,features):
    (root/(id+'.geojson')).write_text(json.dumps({'type':'FeatureCollection','features':features}))
def request(base,path,body=None):
    req=urllib.request.Request(base+path,data=json.dumps(body).encode() if body is not None else None,
        headers={'Content-Type':'application/json'} if body is not None else {})
    try:
        with urllib.request.urlopen(req,timeout=65) as r:return r.status,r.read()
    except urllib.error.HTTPError as e:return e.code,e.read()
def ok(base,path,body=None):
    status,raw=request(base,path,body);assert status==200,(path,status,raw[:200]);return raw
def png(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
def stitch(parts):
    out=Image.new('RGBA',(512,256));out.paste(png(parts[0]),(0,0));out.paste(png(parts[1]),(256,0));return out
@contextlib.contextmanager
def serve(root):
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    url=f'http://127.0.0.1:{port}'
    env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_CONFIG=str(root/'config.json'),MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_AI_ENABLE='0')
    with (root/'server.log').open('wb') as log:
        proc=subprocess.Popen([str(binary)],env=env,stdout=log,stderr=log)
        try:
            for _ in range(160):
                assert proc.poll() is None,(root/'server.log').read_text()
                try:
                    if request(url,'/healthz')[0]==200:break
                except OSError:time.sleep(.15)
            else:raise RuntimeError('server timeout')
            yield url
        finally:
            proc.terminate();proc.wait(timeout=10)
with tempfile.TemporaryDirectory() as tmp:
    root=pathlib.Path(tmp)
    write(root,'city',[poly(230,60,400,200,'residential'),poly(40,100,95,160,'farmland')])
    write(root,'houses',[poly(110,95,125,108,'yes')])
    write(root,'exclusion',[poly(325,110,345,145,'water')])
    write(root,'road1',[line(20,128,490,128)])
    write(root,'road2',[line(280,40,280,220)])
    write(root,'area',[poly(30,10,470,55,'test')])
    mask={'sources':[{'layer_id':'city','filter':{'field':'category','values':['residential']}},
                     {'layer_id':'houses','buffer_m':20,'min_zoom':16},
                     {'layer_id':'exclusion','operation':'exclude'}],
          'inside_stroke':[1,1,1,1]}
    roadstyle={'stroke':[1,.5,0,1],'width':7,'casing':{'width':11,'color':[0,0,0,1]},
           'generalize':False,'road_attributes':True,'road_options':{'max_width_px':10,'width_from_tags':False,'arrows_min_zoom':None,'bridge_extra_px':0},
           'spatial_mask':mask}
    area_style={'fill':[0,1,0,1],'width':0,'spatial_mask':{'sources':[{'layer_id':'city','filter':{'field':'category','op':'not_in','values':['residential']},'buffer_m':100}], 'inside_fill':[1,0,0,1]}}
    layers=[{'id':k,'title':k,'kind':'geojson','path':k+'.geojson','visible':False,'min_zoom':20} for k in ['city','houses','exclusion']]
    layers += [{'id':k,'title':k,'kind':'geojson','path':k+'.geojson','style':roadstyle} for k in ['road1','road2']]
    layers += [{'id':'area','title':'area','kind':'geojson','path':'area.geojson','style':area_style}]
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers}))
    with serve(root) as base:
        assert json.loads(ok(base,'/healthz'))['style_features']['spatial_mask']
        def urls(ids,priorities):
            q=urllib.parse.urlencode(dict(layers=ids,priorities=priorities,renderer='cpu'))
            return [f'/composite/{z}/{i}/{y}.png?'+q for i in [x,x+1]]
        urls2=urls('road1,road2','0,1')
        tiles=[ok(base,path) for path in urls2]
        im=stitch(tiles)
        orange=(255,128,0,255);white=(255,255,255,255)
        for px,expected in [(75,orange),(120,white),(225,orange),(240,white),(255,white),(256,white),(280,white),(335,orange),(390,white),(440,orange)]:
            p=im.getpixel((px,128));assert p==expected,(px,p,expected)
        assert im.getpixel((280,90))==white # crossing uses shared road mesh, not a second black casing
        assert im.getpixel((300,123))[:3]==(0,0,0) # preserved casing
        one=stitch([ok(base,path) for path in urls('road1','0')])
        single=stitch([ok(base,f'/tiles/road1/{z}/{i}/{y}.png?renderer=cpu') for i in [x,x+1]])
        assert one.tobytes()==single.tobytes()
        span=2*half/n;bbox=[-half+x*span,half-(y+1)*span,-half+(x+2)*span,half-y*span]
        q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,bbox)),WIDTH=512,HEIGHT=256,LAYERS='road1,road2',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',PRIORITIES='0,1',renderer='cpu'))
        assert png(ok(base,'/wms?'+q)).tobytes()==im.tobytes()
        body={'zoom':z,'tile_range':{'x_min':x,'x_max':x+1,'y_min':y,'y_max':y},'layers':[{'id':'road1'},{'id':'road2'}],'renderer':'cpu','shared_declutter':{'buffer':4,'priorities':[0,1]}}
        with zipfile.ZipFile(io.BytesIO(ok(base,'/exports/xyz',body))) as archive:
            assert json.loads(archive.read('manifest.json'))['complete']
            assert stitch([archive.read(f'composite/{z}/{i}/{y}.png') for i in [x,x+1]]).tobytes()==im.tobytes()
        inv={**roadstyle,'spatial_mask':{**mask,'invert':True}}
        path=f'/tiles/road1/{z}/{x}/{y}.png?'
        inv_img=png(ok(base,path+urllib.parse.urlencode({'style':json.dumps(inv),'renderer':'cpu'})))
        assert inv_img.getpixel((75,128))==white and inv_img.getpixel((120,128))==orange
        for invalid in [{'layer_id':'no-such-layer'},{'layer_id':'road1'},{'layer_id':'city','filter':{'field':'category','values':[]}}]:
            invalid_style={**roadstyle,'spatial_mask':{'sources':[invalid],'inside_stroke':[1,1,1,1]}}
            assert request(base,path+urllib.parse.urlencode({'style':json.dumps(invalid_style)}))[0]==400
        area=png(ok(base,f'/tiles/area/{z}/{x}/{y}.png?renderer=cpu'))
        assert area.getpixel((50,30))[:3]==(255,0,0) # not_in + ground buffer
        assert area.getpixel((245,30))[:3]==(0,255,0)
        print('PASS: filtered union, subtraction, buffer, inverted condition, polygon fill, hidden source, road junction, XYZ/WMS/ZIP parity')
