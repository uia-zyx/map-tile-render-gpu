#!/usr/bin/env python3
"""Actual native metatile API: expanded render/crops, scope/TTL-key isolation,
unsupported guards, ordinary XYZ/WMS parity on a controlled fixture and real
OSM/elevation group timing. No synthetic data substituted for real timings.
"""
import argparse, concurrent.futures, hashlib, io, json, math, os, pathlib, socket, statistics, subprocess, tempfile, time
from urllib.request import Request, urlopen
from urllib.error import HTTPError
from urllib.parse import urlencode
from PIL import Image, ImageChops

O=20037508.342789244;S=256
def bbox(z,x,y,span=1):
    m=2*O/(2**z)
    return [-O+x*m,O-(y+span)*m,-O+(x+span)*m,O-y*m]
def coordinates(z,x,y,px,py):
    a,_,_,d=bbox(z,x,y);m=2*O/(2**z*S)
    return [180*(a+px*m)/O, math.degrees(math.atan(math.sinh(math.pi*(d-py*m)/O)))]
def png(data,size):
    im=Image.open(io.BytesIO(data)).convert('RGBA')
    assert im.size==(size,size),im.size
    return im
def q(ids,**extra):
    return urlencode(dict(layers=','.join(ids),renderer='cpu',priorities=','.join(map(str,range(len(ids)))),buffer=4,**extra))
def meta(ids,z,x,y,span=2,**extra):
    return f'/metatiles/{z}/{x}/{y}.png?'+q(ids,span=span,**extra)
def xyz(ids,z,x,y):
    return f'/composite/{z}/{x}/{y}.png?'+q(ids)
def wms(ids,z,x,y,span=1):
    return '/wms?'+urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',
        BBOX=','.join(map(str,bbox(z,x,y,span))),WIDTH=S*span,HEIGHT=S*span,LAYERS=','.join(ids),STYLES='',
        FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,
        PRIORITIES=','.join(map(str,range(len(ids)))),renderer='cpu'))
def features(rows):return dict(type='FeatureCollection',features=rows)
def feature(kind,coords,props=None):return dict(type='Feature',geometry=dict(type=kind,coordinates=coords),properties=props or {})

class Native:
    def __init__(self,binary,work,log,projects=None,extra_env=None):
        with socket.socket() as sock:sock.bind(('127.0.0.1',0));self.port=sock.getsockname()[1]
        self.base=f'http://127.0.0.1:{self.port}';self.log=log
        env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
        env.update(MAP_CONFIG=str(work/'config.json'),MAP_RENDERER='cpu',MAP_CPU_THREADS='4',MAP_CPU_PROFILE='1',
            MAP_BIND=f'127.0.0.1:{self.port}',RUST_LOG='info',MAP_LOG_FORMAT='text')
        if projects is not None:env['MAP_PROJECTS_DIR']=str(projects)
        if extra_env:env.update(extra_env)
        self.stream=log.open('wb')
        self.p=subprocess.Popen([str(binary)],cwd=work,env=env,stdout=self.stream,stderr=subprocess.STDOUT)
        try:
            for _ in range(300):
                try:
                    health=json.loads(self.call('/healthz')[2])
                    if health.get('backend')=='cpu':return
                except OSError:pass
                if self.p.poll() is not None:break
                time.sleep(.1)
            raise RuntimeError('native CPU server not ready')
        except BaseException:self.close();raise
    def close(self):
        if self.p.poll() is None:
            self.p.terminate()
            try:self.p.wait(timeout=10)
            except subprocess.TimeoutExpired:self.p.kill();self.p.wait()
        self.stream.close()
    def call(self,path,payload=None,method=None,raw=None,content_type='application/json'):
        data=raw if raw is not None else (json.dumps(payload).encode() if payload is not None else None)
        req=Request(self.base+path,data=data,method=method,headers={'Content-Type':content_type})
        start=time.perf_counter()
        try:
            with urlopen(req,timeout=80) as r:return r.status,r.headers,r.read(),(time.perf_counter()-start)*1000
        except HTTPError as e:return e.code,e.headers,e.read(),(time.perf_counter()-start)*1000
    def get(self,path,expect=None):
        code,h,b,ms=self.call(path)
        assert code==200,(path,code,b[:500])
        if expect is not None:assert h.get('x-map-cache')==expect,(path,h.get('x-map-cache'),expect)
        return b,ms
    def json(self,path,payload=None,method=None,**kwargs):
        code,_,b,_=self.call(path,payload,method,**kwargs)
        assert code==200,(path,code,b[:500])
        return json.loads(b)
    def count_profiles(self):
        return self.log.read_text(errors='replace').count('CPU_COMPOSITE_PROFILE')

def fixture(work):
    work.mkdir(parents=True,exist_ok=True)
    z,x,y=4,4,6
    pt=lambda a,b:coordinates(z,x,y,a,b)
    poly=[pt(200,40),pt(320,40),pt(320,450),pt(200,450),pt(200,40)]
    rows={
      'land':[feature('Polygon',[poly])],
      'roads':[feature('LineString',[pt(0,200),pt(512,200)],{'name':'Улица'})],
      'names':[feature('Point',pt(a,b),{'name':name,'priority':p}) for a,b,name,p in [
          (248,120,'Запад',2),(270,120,'Восток',1),(265,273,'Юг',3),(420,420,'Лес',1)]]
    }
    for k,v in rows.items():(work/(k+'.geojson')).write_text(json.dumps(features(v),ensure_ascii=False))
    z0=[0,0,0,0]
    def layer(id,style):return dict(id=id,title=id,kind='geojson',path=str(work/(id+'.geojson')),style=style)
    layers=[
      layer('land',dict(fill=[.35,.72,.44,1.],stroke=z0,point=z0,radius=0.,generalize=False)),
      layer('roads',dict(fill=z0,point=z0,radius=0.,stroke=[.8,.4,.1,1.],width=3.,dash=[12.,8.],generalize=False)),
      layer('names',dict(fill=z0,stroke=z0,point=[.15,.3,.8,1.],radius=4.,symbol=dict(shape='square'),
        label=dict(field='name',priority_field='priority',size=14.,halo_width=2.,placement='point'),generalize=False)),
      dict(id='unsupported',title='unsupported',kind='geojson',path=str(work/'land.geojson'),
        style=dict(fill=[.4,.5,.5,1.],building_aggregation=dict(min_zoom=0,max_zoom=22))),
    ]
    # An aligned physical source on the exact native 512-pixel footprint.
    pgm=work/'gradient.pgm';pgm.write_bytes(b'P5\n512 512\n255\n'+bytes(50+(x//8+y//8)%180 for y in range(512) for x in range(512)))
    dem=work/'gradient.tif';a,b,c,d=bbox(z,x,y,2)
    subprocess.run(['gdal_translate','-of','GTiff','-a_srs','EPSG:3857','-a_ullr',str(a),str(d),str(c),str(b),str(pgm),str(dem)],check=True,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE,timeout=30)
    layers[:0]=[dict(id='raster',title='aligned raster',kind='raster',path=str(dem)),
        dict(id='shade',title='aligned shade',kind='hillshade',path=str(dem),opacity=.4,blend_mode='multiply')]
    (work/'config.json').write_text(json.dumps(dict(renderer='cpu',layers=layers)))
    return z,x,y

def synthetic(binary,out):
    out.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
      work=pathlib.Path(tmp);z,x,y=fixture(work);server=Native(binary,work,out/'synthetic.log',work/'projects')
      try:
        cap=server.json('/metatiles/capabilities')
        assert cap['single_expanded_pass'] and cap['output_sizes']==[256,512,1024] and not cap['hidpi_same_footprint']
        vector=['land','roads','names'];mixed=['raster','shade',*vector]
        for ids in [vector,mixed]:
            native={}
            before=server.count_profiles()
            for dy in range(2):
                for dx in range(2):
                    data,_=server.get(xyz(ids,z,x+dx,y+dy),'MISS')
                    native[dx,dy]=data
            assert server.count_profiles()-before==4
            before=server.count_profiles()
            data,_=server.get(meta(ids,z,x,y),'MISS')
            full=png(data,512)
            assert server.count_profiles()-before==1, 'expanded pass rendered child tiles'
            for dy in range(2):
                for dx in range(2):
                    cropdata,_=server.get(meta(ids,z,x,y,crop_x=dx,crop_y=dy),'HIT')
                    crop=png(cropdata,256)
                    assert crop.tobytes()==full.crop((dx*256,dy*256,(dx+1)*256,(dy+1)*256)).tobytes()
                    expected=png(native[dx,dy],256)
                    assert crop.tobytes()==expected.tobytes(),('controlled fixture differs from native crop',ids,dx,dy)
                    w,_=server.get(wms(ids,z,x+dx,y+dy))
                    assert png(w,256).tobytes()==expected.tobytes()
            (out/('synthetic-'+('terrain' if ids==mixed else 'vector')+'.png')).write_bytes(data)
        # 1024 is an expanded 4x4 native viewport, not HiDPI for one cell.
        data,_=server.get(meta(vector,z,4,4,span=4),'MISS')
        big=png(data,1024)
        cropdata,_=server.get(meta(vector,z,4,4,span=4,crop_x=0,crop_y=2),'HIT')
        assert png(cropdata,256).tobytes()==big.crop((0,512,256,768)).tobytes()
        (out/'synthetic-1024.png').write_bytes(data)
        for path in [meta(vector,z,x+1,y),meta(vector,z,x,y,span=3),meta(vector,z,x,y,crop_x=2,crop_y=0),
                     meta(vector,z,x,y,crop_x=1),meta(['unsupported'],z,x,y),
                     meta(vector,z,x,y).replace('renderer=cpu','renderer=gpu')]:
            code,_,body,_=server.call(path);assert code==400,(path,code,body[:300])
        # Each active project has an independent revision and cache namespace.
        models={}
        for slug,points in [('alpha',[feature('Point',coordinates(z,x,y,90,90))]),
                            ('beta',[feature('Point',coordinates(z,x,y,140,140))])]:
            prefix='/api/projects/'+slug
            server.json(prefix,dict(title=slug,clone_configured=False))
            asset=server.json(prefix+'/assets/import?name=points.geojson',method='POST',raw=json.dumps(features(points)).encode(),content_type='application/octet-stream')
            model=dict(title=slug,sources=[dict(kind='asset',id='v',path=asset['path'])],
                nodes=[dict(kind='layer',id='same',title='Same ID',source_id='v',style=dict(point=[1.,0.,0.,1.],radius=7.))])
            server.json(prefix,model,method='PUT');models[slug]=model
        a,_=server.get('/api/projects/alpha'+meta(['same'],z,x,y),'MISS')
        b,_=server.get('/api/projects/beta'+meta(['same'],z,x,y),'MISS')
        assert a!=b
        again,_=server.get('/api/projects/alpha'+meta(['same'],z,x,y),'HIT');assert again==a
        models['alpha']['nodes'][0]['style']['point']=[0.,0.,1.,1.]
        server.json('/api/projects/alpha',models['alpha'],method='PUT')
        changed,_=server.get('/api/projects/alpha'+meta(['same'],z,x,y),'MISS')
        assert changed!=a
        retained,_=server.get('/api/projects/beta'+meta(['same'],z,x,y),'HIT')
        assert retained==b
        # Span=1 uses exactly the ordinary native saved-composite key.
        native_one,_=server.get(xyz(vector,z,x,y),'HIT')
        meta_one,_=server.get(meta(vector,z,x,y,span=1),'HIT')
        assert native_one==meta_one
        # A dropped socket must not leave the expanded admission slot stuck.
        with socket.create_connection(('127.0.0.1',server.port),timeout=2) as sock:
            path=meta(mixed,z,4,4,span=4)
            sock.sendall(f'GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{server.port}\r\nConnection: close\r\n\r\n'.encode())
            time.sleep(.03)
        for _ in range(120):
            code,_,b,_=server.call(meta(vector,z,x,y))
            if code==200:break
            assert code==503,code
            time.sleep(.1)
        else:raise AssertionError('cancelled expanded viewport slot never returned')
        print('METATILE SYNTHETIC PASS: 512/1024, one expanded pass, crops, real GDAL, exact native XYZ/WMS, scope/cache, invalid guards, cancelled socket recovery',flush=True)
      finally:server.close()

def diff(a,b):
    d=ImageChops.difference(a,b)
    hist=d.histogram();count=a.width*a.height
    changed=sum(pixel!=(0,0,0,0) for pixel in d.getdata())
    return dict(changed_pixels=changed,total_pixels=count,changed_fraction=changed/count,
        mean_abs=sum((i%256)*v for i,v in enumerate(hist))/(count*4),max_abs=max((i%256 for i,v in enumerate(hist) if v),default=0))
def stats(values):
    x=sorted(values)
    return dict(n=len(x),p50_ms=statistics.median(x),p95_ms=x[min(len(x)-1,math.ceil(.95*len(x))-1)])
def real(binary,work,out):
    out.mkdir(parents=True,exist_ok=True)
    config=json.loads((work/'config.json').read_text());ids=[l['id'] for l in config['layers']]
    z=15;lon,lat=config['view']['lon'],config['view']['lat'];n=2**z
    cx=int((lon+180)/360*n);cy=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n);cx-=cx%2;cy-=cy%2
    groups=[(cx,cy),(cx+2,cy),(cx,cy+2)]
    baseline=Native(binary,work,out/'real-native.log');expanded=Native(binary,work,out/'real-meta.log')
    rows=[]
    try:
        for i,(x,y) in enumerate(groups):
            def normal():
                before=baseline.count_profiles();start=time.perf_counter()
                tasks=[(dx,dy) for dy in range(2) for dx in range(2)]
                def one(pos):
                    dx,dy=pos;data,_=baseline.get(xyz(ids,z,x+dx,y+dy),'MISS')
                    return pos,data
                with concurrent.futures.ThreadPoolExecutor(2) as pool:r=dict(pool.map(one,tasks))
                elapsed=(time.perf_counter()-start)*1000
                assert baseline.count_profiles()-before==4
                image=Image.new('RGBA',(512,512))
                for (dx,dy),data in r.items():image.paste(png(data,256),(dx*256,dy*256))
                return elapsed,image,r
            def wide():
                before=expanded.count_profiles();data,ms=expanded.get(meta(ids,z,x,y),'MISS')
                assert expanded.count_profiles()-before==1
                again,warm=expanded.get(meta(ids,z,x,y),'HIT');assert data==again
                image=png(data,512)
                for dy in range(2):
                  for dx in range(2):
                    cropped,_=expanded.get(meta(ids,z,x,y,crop_x=dx,crop_y=dy),'HIT')
                    assert png(cropped,256).tobytes()==image.crop((dx*256,dy*256,(dx+1)*256,(dy+1)*256)).tobytes()
                assert expanded.count_profiles()-before==1
                return ms,warm,image,data
            if i%2==0:
                normal_ms,mosaic,native=normal();meta_ms,warm,im,data=wide()
            else:
                meta_ms,warm,im,data=wide();normal_ms,mosaic,native=normal()
            comparison=diff(mosaic,im)
            # Ordinary WMS remains a native-tile mosaic. Compare same footprint
            # as a reference but report any legitimate expanded-pass differences.
            w,_=baseline.get(wms(ids,z,x,y,2));wim=png(w,512)
            wdiff=diff(mosaic,wim)
            rows.append(dict(group=[x,y],native_parallel2_ms=normal_ms,meta_ms=meta_ms,meta_warm_ms=warm,
                native_vs_meta=comparison,native_vs_wms=wdiff,meta_sha256=hashlib.sha256(data).hexdigest()))
            if i==0:
                mosaic.save(out/'real-native-mosaic.png');(out/'real-meta.png').write_bytes(data);(out/'real-wms.png').write_bytes(w)
        result=dict(source=json.loads((work/'source.json').read_text()),cpu_workers=4,affinity=len(os.sched_getaffinity(0)),
            groups=rows,native_parallel2=stats([r['native_parallel2_ms'] for r in rows]),
            expanded=stats([r['meta_ms'] for r in rows]),expanded_warm=stats([r['meta_warm_ms'] for r in rows]),
            one_pass_and_exact_cached_crop=True,real_native_pixel_parity=all(r['native_vs_meta']['changed_pixels']==0 for r in rows))
        (out/'metatile-real-profile.json').write_text(json.dumps(result,indent=2))
        print('METATILE_REAL_PROFILE',json.dumps(result),flush=True)
    finally:baseline.close();expanded.close()

if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('binary',type=pathlib.Path);p.add_argument('output',type=pathlib.Path)
    p.add_argument('--real',type=pathlib.Path)
    a=p.parse_args();binary=a.binary.resolve();out=a.output.resolve()
    synthetic(binary,out)
    if a.real:real(binary,a.real.resolve(),out)
