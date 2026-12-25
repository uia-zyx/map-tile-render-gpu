"""Actual local synthetic fixture DEM + isolated scoped render and restart. python tests/hillshade_controls_http_smoke.py target/debug/map-tile-render-gpu"""
import contextlib, io, json, math, os, pathlib, socket, subprocess, sys, tempfile, time
import urllib.error, urllib.request, urllib.parse, zipfile
from PIL import Image, ImageChops

binary=pathlib.Path(sys.argv[1]).resolve()
dem=pathlib.Path(__file__).resolve().parents[1]/'tests/fixtures/regional/data/test-dem.tif'
def call(base,path,method='GET',body=None):
    req=urllib.request.Request(base+path,method=method,data=None if body is None else json.dumps(body).encode(),headers={'Content-Type':'application/json'})
    try:
        with urllib.request.urlopen(req,timeout=60) as f:return f.status,f.read()
    except urllib.error.HTTPError as e:return e.code,e.read()

def ok(base,path,method='GET',body=None):
    status,raw=call(base,path,method,body)
    assert status==200,(path,status,raw[:200])
    return raw

def img(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
@contextlib.contextmanager
def renderer(root):
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    base=f'http://127.0.0.1:{port}'
    env=dict(os.environ,MAP_BIND=f'127.0.0.1:{port}',MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_AI_ENABLE='0',MAP_PROJECTS_DIR=str(root/'projects'),MAP_PATTERNS_DIR=str(root/'patterns'))
    env.pop('MAP_WEB_DIST',None)
    proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(120):
            try:
                if call(base,'/healthz')[0]==200:break
            except OSError:pass
            time.sleep(.1)
        else:raise AssertionError('renderer readiness timeout')
        yield base
    finally:
        proc.terminate()
        try:proc.wait(timeout=5)
        except subprocess.TimeoutExpired:proc.kill();proc.wait()

z=15;n=2**z;x=int((37.62+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(54.19)))/math.pi)/2*n)
tile=f'/tiles/shade/{z}/{x}/{y}.png?renderer=cpu'
regular=dict(mode='regular',algorithm='horn',azimuth=0,altitude=30,z_factor=1,scale=1,compute_edges=True)
other={**regular,'azimuth':180}
def scoped(slug):return '/api/projects/'+slug
def settings(base,slug):return json.loads(ok(base,scoped(slug)+'/layers'))[0]['hillshade']
with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d)
    geom={'type':'FeatureCollection','features':[]}
    (root/'data.geojson').write_text(json.dumps(geom))
    # This independent halo oracle needs both raster windows to sample the
    # same metric grid. A curved UTM->3857 transform can differ slightly when
    # GDAL's default approximate transformer subdivides a 258px vs 514px
    # window. Reproject the synthetic fixture once, on an exact aligned grid;
    # then compare runtime tile halo with independent 514px reference exactly.
    # UTM reprojection/preview are exercised by the other terrain tests.
    subprocess.run(['gdalwarp','-q','-overwrite','-t_srs','EPSG:3857','-tr','50','50','-tap',
                    '-et','0','-r','bilinear','-ot','Float32','-dstnodata','-9999',
                    str(dem),str(root/'dem.tif')],check=True)
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[{'id':'shade','title':'synthetic fixture DEM','kind':'hillshade','path':'dem.tif'},{'id':'vector','title':'Vector','kind':'geojson','path':'data.geojson'}]}))
    with renderer(root) as b:
        orig=img(ok(b,tile));assert orig.getchannel('A').getbbox()
        for slug,opts in [('north',regular),('south',other)]:
            draft=json.loads(ok(b,scoped(slug),'POST',{'title':slug}))['active']
            draft['nodes'][0]['hillshade']=opts
            ok(b,scoped(slug),'PUT',draft)
            assert settings(b,slug)==opts
        north=img(ok(b,scoped('north')+tile));south=img(ok(b,scoped('south')+tile))
        assert north.tobytes()!=south.tobytes() and north.tobytes()!=orig.tobytes()
        assert img(ok(b,tile)).tobytes()==orig.tobytes()
        # A two-tile WMS at native resolution must equal the corresponding XYZ mosaic.
        o=20037508.342789244;span=2*o/n;x0=-o+x*span;y1=o-y*span
        q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=f'{x0},{y1-span},{x0+2*span},{y1}',WIDTH=512,HEIGHT=256,LAYERS='shade',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu'))
        prefix=scoped('north');adj=img(ok(b,prefix+f'/tiles/shade/{z}/{x+1}/{y}.png?renderer=cpu'))
        wms=img(ok(b,prefix+'/wms?'+q))
        assert wms.crop((0,0,256,256)).tobytes()==north.tobytes()
        assert wms.crop((256,0,512,256)).tobytes()==adj.tobytes()
        # Independent 512px GDAL reference (not composed by server): verify the
        # actual elevation halo across both X/Y seams, not just shared cache.
        def gdal(*args):
            subprocess.run(args,check=True,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        halo=span/256
        warp=root/'reference-warp.tif';shade=root/'reference-shade.tif';png=root/'reference.png'
        gdal('gdalwarp','-overwrite','-of','GTiff','-t_srs','EPSG:3857','-te',
             str(x0-halo),str(y1-2*span-halo),str(x0+2*span+halo),str(y1+halo),
             '-ts','514','514','-r','bilinear','-wm','64','-ot','Float32','-dstnodata','-9999',
             str(root/'dem.tif'),str(warp))
        gdal('gdaldem','hillshade',str(warp),str(shade),'-of','GTiff','-compute_edges','-az','0','-alt','30','-s','1')
        gdal('gdal_translate','-of','PNG','-srcwin','1','1','512','512',str(shade),str(png))
        reference=Image.open(png).convert('RGBA')
        assert reference.crop((0,0,256,256)).tobytes()==north.tobytes()
        assert reference.crop((256,0,512,256)).tobytes()==adj.tobytes()
        for xx in range(2):
            lower=img(ok(b,prefix+f'/tiles/shade/{z}/{x+xx}/{y+1}.png?renderer=cpu'))
            assert reference.crop((xx*256,256,(xx+1)*256,512)).tobytes()==lower.tobytes()
        archive=ok(b,prefix+'/exports/xyz','POST',{'zoom':z,'tile_range':{'x_min':x,'x_max':x+1,'y_min':y,'y_max':y},'layers':[{'id':'shade'}],'renderer':'cpu'})
        with zipfile.ZipFile(io.BytesIO(archive)) as f:
            assert img(f.read(f'shade/{z}/{x}/{y}.png')).tobytes()==north.tobytes()
            assert img(f.read(f'shade/{z}/{x+1}/{y}.png')).tobytes()==adj.tobytes()
        draft=json.loads(ok(b,prefix))['active']
        for invalid in [{**regular,'mode':'multidirectional'},{**regular,'mode':'igor'},{**regular,'z_factor':0},{**regular,'scale':1001},{**regular,'args':['-q']}]:
            draft['nodes'][0]['hillshade']=invalid
            assert call(b,prefix,'PUT',draft)[0] in (400,422)
        draft['nodes'][0]['hillshade']=regular;draft['nodes'][1]['hillshade']=regular
        assert call(b,prefix,'PUT',draft)[0] in (400,422)
        assert img(ok(b,prefix+tile)).tobytes()==north.tobytes()
    with renderer(root) as b:
        assert settings(b,'north')==regular and settings(b,'south')==other
        assert img(ok(b,scoped('north')+tile)).tobytes()==north.tobytes()
        assert img(ok(b,scoped('south')+tile)).tobytes()==south.tobytes()
        assert img(ok(b,tile)).tobytes()==orig.tobytes()
print('PASS: actual synthetic DEM settings, mode validation, WMS/XYZ/ZIP parity, project isolation and restart')
