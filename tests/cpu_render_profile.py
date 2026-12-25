#!/usr/bin/env python3
"""Paired native CPU profile of real civilian OSM geometry + Copernicus DEM.
No timing assertion: report p50/p95, exact encoded PNG/RGBA parity, cold versus
saved composite HIT, and per-stage wall time. Both binaries share one host,
one source snapshot, one config, four configured CPU render workers. The
former halo baseline disables raster prefetch; candidate uses normal policy.
"""
import argparse, hashlib, io, json, math, os, pathlib, re, socket, statistics, subprocess, sys, time
from urllib.request import urlopen
from urllib.parse import urlencode

ORIGIN = 20037508.342789244
BBOX = '37.45,54.10,37.78,54.32'
CENTER = (37.618, 54.193)
ZOOM = 15
WIDTH = 256
ANSI = re.compile(r'\x1b\[[0-9;]*m')
FIELDS = re.compile(r'([a-z_]+)=([0-9]+(?:\.[0-9]+)?)')

def digest(path):
    h = hashlib.sha256()
    with pathlib.Path(path).open('rb') as f:
        for chunk in iter(lambda: f.read(1024*1024), b''): h.update(chunk)
    return h.hexdigest()

def run(args, cwd=None):
    subprocess.run(args, cwd=cwd, stdin=subprocess.DEVNULL, check=True, timeout=180)

def prepare(pbf, dem, work, osmium):
    work.mkdir(parents=True, exist_ok=True)
    clip = work/'tula-city.osm.pbf'; raw = work/'tula-city.geojson'
    run([osmium,'extract','--strategy','complete_ways','-b',BBOX,'-o',str(clip),'-O',str(pbf)])
    run([osmium,'export','--geometry-types','point,linestring,polygon','-f','geojson','-o',str(raw),'-O',str(clip)])
    data = json.loads(raw.read_text())
    assert data.get('type')=='FeatureCollection'
    groups={k:[] for k in ('green','water','buildings','roads','names','area-names')}
    for f in data['features']:
        tags=f.get('properties') or {}; geo=f.get('geometry')
        if not geo or 'military' in tags or tags.get('landuse')=='military':continue
        kind=geo['type']; name=tags.get('name')
        clean={k:tags[k] for k in ('name','highway','building','natural','landuse','waterway','leisure','amenity') if isinstance(tags.get(k),str)}
        row=dict(type='Feature',properties=clean,geometry=geo)
        if kind in ('Polygon','MultiPolygon'):
            if tags.get('building') and tags.get('building')!='no':groups['buildings'].append(row)
            elif tags.get('natural') in ('water','wetland') or tags.get('waterway')=='riverbank':groups['water'].append(row)
            elif tags.get('natural') in ('wood','grassland','scrub') or tags.get('landuse') in ('forest','grass','meadow') or tags.get('leisure') in ('park','garden'):
                groups['green'].append(row)
                if name:groups['area-names'].append(row)
        elif kind in ('LineString','MultiLineString') and tags.get('highway'):
            groups['roads'].append(row)
        elif kind in ('Point','MultiPoint') and isinstance(name,str) and name.strip():
            groups['names'].append(row)
    counts={k:len(v) for k,v in groups.items()}
    assert counts['buildings']>1000 and counts['roads']>500 and counts['names']>100,counts
    for k,features in groups.items():
        (work/(k+'.geojson')).write_text(json.dumps(dict(type='FeatureCollection',features=features),ensure_ascii=False,separators=(',',':')))
    # Color actual elevation values, not fictitious terrain. Native renderer
    # will reproject the local GeoTIFF and compute shaded relief itself.
    palette=work/'relief.txt';palette.write_text('0 40 95 120\n80 120 175 128\n150 190 205 142\n240 220 207 175\n350 244 230 220\nnv 0 0 0 0\n')
    color=work/'relief.tif'
    run(['gdaldem','color-relief',str(dem),str(palette),str(color),'-alpha','-of','GTiff'])
    zero=[0.,0.,0.,0.]
    def label(placement, size=14):
        return dict(field='name',placement=placement,size=size,halo_width=2.,halo=[1.,1.,1.,1.],color=[.12,.13,.14,1.],repeat_distance=128.)
    def vector(id, **style):
        return dict(id=id,title=id,kind='geojson',path=str(work/(id+'.geojson')),style=dict(point=zero,radius=0.,**style))
    layers=[
      dict(id='relief',title='Actual elevation color',kind='raster',path=str(color)),
      dict(id='hillshade',title='Actual elevation shade',kind='hillshade',path=str(dem),opacity=.38,blend_mode='multiply'),
      vector('green',fill=[.78,.9,.72,.92],stroke=zero),
      vector('water',fill=[.46,.75,.9,1.],stroke=[.28,.6,.8,1.],width=.7),
      vector('buildings',fill=[.72,.69,.65,1.],stroke=[.48,.46,.43,1.],width=.5),
      vector('roads',fill=zero,stroke=[.9,.78,.54,1.],width=2.2,casing=dict(color=[.58,.5,.4,1.],width=3.5),label=label('line',13.5)),
      vector('area-names',fill=zero,stroke=zero,label=label('polygon')),
      vector('names',fill=zero,stroke=zero,label=label('point',13.5)),
    ]
    config=dict(renderer='cpu',attribution='© OpenStreetMap contributors (ODbL) · Copernicus DEM',view=dict(lon=CENTER[0],lat=CENTER[1],zoom=ZOOM),layers=layers)
    (work/'config.json').write_text(json.dumps(config))
    meta=dict(pbf_sha256=digest(pbf),dem_sha256=digest(dem),clip_sha256=digest(clip),feature_counts=counts,bbox=BBOX,center=CENTER,zoom=ZOOM)
    (work/'source.json').write_text(json.dumps(meta,indent=2))
    print('REAL CPU PROFILE FIXTURE',json.dumps(meta),flush=True)

def tile(z, lon, lat):
    n=2**z
    return (int((lon+180)/360*n), int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n))

def bbox(z,x,y,n=1):
    span=2*ORIGIN/2**z
    return (-ORIGIN+x*span,ORIGIN-(y+n)*span,-ORIGIN+(x+n)*span,ORIGIN-y*span)

def parse_profiles(text):
    rows=[]
    for line in text.splitlines():
        plain=ANSI.sub('',line)
        for marker in ('CPU_COMPOSITE_PROFILE','CPU_PNG_PROFILE'):
            if marker in plain:
                values={k:float(v) for k,v in FIELDS.findall(plain)}
                rows.append(dict(kind=marker,**values))
    return rows

class Server:
    def __init__(self,binary,work,out,name):
        with socket.socket() as sock:
            sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
        self.base=f'http://127.0.0.1:{port}';self.log=out/(name+'.log')
        self.name=name;self.offset=0
        env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
        env.update(MAP_CONFIG=str(work/'config.json'),MAP_RENDERER='cpu',MAP_CPU_THREADS='4',
                   MAP_CPU_PROFILE='1',MAP_CPU_RASTER_PREFETCH='0' if name=='baseline' else 'auto',
                   MAP_BIND=f'127.0.0.1:{port}',RUST_LOG='info')
        self.stream=self.log.open('wb')
        start=time.perf_counter()
        self.process=subprocess.Popen([str(binary)],cwd=work,env=env,stdout=self.stream,stderr=subprocess.STDOUT)
        try:
            for _ in range(300):
                try:
                    with urlopen(self.base+'/healthz',timeout=1) as r:
                        health=json.load(r)
                        assert health['backend']=='cpu'
                        self.startup_ms=(time.perf_counter()-start)*1000
                        return
                except OSError:
                    if self.process.poll() is not None:break
                    time.sleep(.1)
            raise RuntimeError(f'{name} not ready')
        except BaseException:
            self.close()
            raise
    def close(self):
        if self.process.poll() is None:
            self.process.terminate()
            try:self.process.wait(timeout=10)
            except subprocess.TimeoutExpired:self.process.kill();self.process.wait()
        self.stream.close()
    def request(self,path,expect=None):
        start=time.perf_counter()
        with urlopen(self.base+path,timeout=80) as r:
            data=r.read();cache=r.headers.get('x-map-cache')
        elapsed=(time.perf_counter()-start)*1000
        if expect is not None:assert cache==expect,(self.name,cache,expect)
        # Native tracing emits stage durations before response. Read only new
        # bytes, not historical requests; no source identifiers are logged.
        with self.log.open('rb') as f:
            f.seek(self.offset);log=f.read();self.offset=f.tell()
        return dict(ms=elapsed,cache=cache,sha256=hashlib.sha256(data).hexdigest(),
                    profiles=parse_profiles(log.decode(errors='replace'))),data

def qxyz(ids,x,y):
    return f'/composite/{ZOOM}/{x}/{y}.png?'+urlencode(dict(layers=','.join(ids),renderer='cpu',buffer=4,priorities=','.join(map(str,range(len(ids))))))
def qwms(ids,x,y,n=1):
    return '/wms?'+urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,bbox(ZOOM,x,y,n))),WIDTH=WIDTH*n,HEIGHT=WIDTH*n,LAYERS=','.join(ids),STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,PRIORITIES=','.join(map(str,range(len(ids)))),renderer='cpu'))

def stats(values):
    ordered=sorted(values)
    return dict(n=len(values),p50_ms=statistics.median(ordered),p95_ms=ordered[min(len(ordered)-1,math.ceil(.95*len(ordered))-1)])

def benchmark(baseline, candidate, work, out):
    from PIL import Image
    out.mkdir(parents=True,exist_ok=True)
    servers={}
    try:
        for name,path in [('baseline',baseline),('candidate',candidate)]:
            servers[name]=Server(path,work,out,name)
        config=json.loads((work/'config.json').read_text())
        full=[l['id'] for l in config['layers']]
        vector=[l['id'] for l in config['layers'] if l['kind']=='geojson']
        cx,cy=tile(ZOOM,*CENTER)
        positions=[(cx+dx,cy+dy) for dy in (-1,0,1) for dx in (-1,0,1)]
        records={}
        for scenario,ids in [('vector',vector),('vector-terrain',full)]:
            records[scenario]={'baseline':{'cold':[],'warm':[]},'candidate':{'cold':[],'warm':[]}}
            for i,(x,y) in enumerate(positions):
                path=qxyz(ids,x,y);images={}
                for name in (['baseline','candidate'] if i%2==0 else ['candidate','baseline']):
                    cold,data=servers[name].request(path,'MISS')
                    # No cache reuse across servers. Warm measured separately
                    # after that process has produced and stored its cold PNG.
                    warm,again=servers[name].request(path,'HIT')
                    assert data==again
                    assert cold['profiles'] and any(p.get('kind')=='CPU_COMPOSITE_PROFILE' for p in cold['profiles'])
                    assert not warm['profiles']
                    records[scenario][name]['cold'].append(cold);records[scenario][name]['warm'].append(warm)
                    images[name]=data
                assert images['baseline']==images['candidate'],('encoded XYZ mismatch',scenario,x,y)
                a,b=(Image.open(io.BytesIO(images[n])).convert('RGBA') for n in ('baseline','candidate'))
                assert a.size==b.size==(256,256) and a.tobytes()==b.tobytes()
                if i==4:(out/(scenario+'-actual.png')).write_bytes(images['candidate'])
            # In this fixture all overlay candidates are text (point radius=0).
            # Prove at least some labels were really painted, not blank timing.
            for name in servers:
                profiles=[p for rec in records[scenario][name]['cold'] for p in rec['profiles'] if p['kind']=='CPU_COMPOSITE_PROFILE']
                painted=sum(p.get('painted',0) for p in profiles)
                assert painted>0,(scenario,name,painted)
                expected_prefetch=2 if scenario=='vector-terrain' and name=='candidate' else 0
                assert all(p.get('prefetched_rasters')==expected_prefetch for p in profiles),(scenario,name,profiles)
        records['wms-512']={'baseline':[],'candidate':[]}
        # Disjoint new tiles: no earlier saved composite or raster cache hits.
        for i,(x,y) in enumerate([(cx+2,cy-1),(cx-3,cy+1)]):
            path=qwms(full,x,y,2);images={}
            for name in (['baseline','candidate'] if i%2==0 else ['candidate','baseline']):
                rec,data=servers[name].request(path)
                records['wms-512'][name].append(rec);images[name]=data
                profiles=[p for p in rec['profiles'] if p['kind']=='CPU_COMPOSITE_PROFILE']
                assert profiles and all(p.get('prefetched_rasters')==(2 if name=='candidate' else 0) for p in profiles),(name,profiles)
            a,b=(Image.open(io.BytesIO(images[n])).convert('RGBA') for n in ('baseline','candidate'))
            assert a.size==b.size==(512,512) and a.tobytes()==b.tobytes()
            assert images['baseline']==images['candidate'],('encoded WMS mismatch',i)
            if i==0:(out/'wms-512-actual.png').write_bytes(images['candidate'])
        summaries={}
        for scenario in ('vector','vector-terrain'):
            summaries[scenario]={}
            for name in servers:
                cold=records[scenario][name]['cold'];warm=records[scenario][name]['warm']
                # Sequential request stage times are wall times, not summed
                # thread CPU. Source_wait includes ordered prefetch wait.
                # Raster_source is sum of individual calls, potentially
                # overlapping; source_wait+raster_wait is exclusive wait.
                profiles=[p for r in cold for p in r['profiles'] if p['kind']=='CPU_COMPOSITE_PROFILE']
                fields={k:statistics.median([p[k] for p in profiles if k in p]) for k in profiles[0] if k.endswith('_ms')}
                png=[p['png_ms'] for r in cold for p in r['profiles'] if p['kind']=='CPU_PNG_PROFILE']
                summaries[scenario][name]=dict(cold=stats([r['ms'] for r in cold]),warm=stats([r['ms'] for r in warm]),
                    stage_p50_ms=fields,png_p50_ms=statistics.median(png),
                    painted=sum(p.get('painted',0) for p in profiles),prefetched_rasters=sum(p.get('prefetched_rasters',0) for p in profiles))
        summaries['wms-512']={name:stats([r['ms'] for r in records['wms-512'][name]]) for name in servers}
        results=dict(source=json.loads((work/'source.json').read_text()),cpu_workers=4,logical_cpus=os.cpu_count(),
            affinity_cpus=len(os.sched_getaffinity(0)) if hasattr(os,'sched_getaffinity') else None,
            startup_ms={name:s.startup_ms for name,s in servers.items()},summary=summaries,records=records,
            exact_encoded_xyz_and_wms=True,baseline_raster_prefetch=False,candidate_raster_prefetch='automatic >=4 CPUs')
        (out/'cpu-profile.json').write_text(json.dumps(results,indent=2))
        print('CPU_PROFILE_REAL_PAIR',json.dumps(dict(source=results['source'],cpu_workers=4,affinity_cpus=results['affinity_cpus'],startup_ms=results['startup_ms'],summary=summaries,exact_encoded_xyz_and_wms=True)),flush=True)
    finally:
        for s in servers.values():s.close()

if __name__=='__main__':
    p=argparse.ArgumentParser();sub=p.add_subparsers(dest='mode',required=True)
    a=sub.add_parser('prepare');a.add_argument('pbf',type=pathlib.Path);a.add_argument('dem',type=pathlib.Path);a.add_argument('work',type=pathlib.Path);a.add_argument('--osmium',default='osmium')
    a=sub.add_parser('benchmark');a.add_argument('baseline',type=pathlib.Path);a.add_argument('candidate',type=pathlib.Path);a.add_argument('work',type=pathlib.Path);a.add_argument('out',type=pathlib.Path)
    args=p.parse_args()
    if args.mode=='prepare':prepare(args.pbf.resolve(),args.dem.resolve(),args.work.resolve(),args.osmium)
    else:benchmark(args.baseline.resolve(),args.candidate.resolve(),args.work.resolve(),args.out.resolve())
