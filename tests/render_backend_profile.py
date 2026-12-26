#!/usr/bin/env python3
"""Paired CPU and WGPU/CUDA map HTTP profile. Same BBOX/style/size per pair.
No speed assertions; cache hits, within-backend PNG bytes and adapter identity
are enforced. CI software Vulkan is explicitly not a physical GPU benchmark.
"""
import argparse, hashlib, io, json, os, pathlib, socket, subprocess, time
from urllib.request import urlopen
from urllib.parse import urlencode
from cpu_render_profile import tile,bbox,stats,parse_profiles
from PIL import Image

def request(base,path):
    start=time.perf_counter()
    with urlopen(base+path,timeout=120) as r:
        raw=r.read();cache=r.headers.get('x-map-cache')
    return dict(ms=(time.perf_counter()-start)*1000,cache=cache,
                sha256=hashlib.sha256(raw).hexdigest()),raw

def health(base):
    with urlopen(base+'/healthz',timeout=5) as r:return json.load(r)

def identity(h):
    return {k:h.get(k) for k in ('backend','adapter','software','hardware_confirmed','gpu_available')}

def layers(base,z):
    with urlopen(base+'/layers',timeout=10) as r:ls=json.load(r)
    return [l['id'] for l in ls if l['visible'] and l['min_zoom']<=z<=l['max_zoom']]

def xyz(ids,z,x,y,renderer):
    q=urlencode(dict(layers=','.join(ids),renderer=renderer,buffer=4,priorities=','.join(map(str,range(len(ids))))))
    return f'/composite/{z}/{x}/{y}.png?'+q

def wms(ids,z,x,y,renderer):
    q=urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',
       BBOX=','.join(map(str,bbox(z,x,y,2))),WIDTH=512,HEIGHT=512,LAYERS=','.join(ids),STYLES='',
       FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,
       PRIORITIES=','.join(map(str,range(len(ids)))),renderer=renderer))
    return '/wms?'+q

class Server:
    def __init__(self,binary,config,backend,out,name):
        with socket.socket() as sock:
            sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
        self.base=f'http://127.0.0.1:{port}';self.log=out/(name+'.log');self.offset=0
        env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_REGION_DSN'}
        env.update(MAP_CONFIG=str(config),MAP_RENDERER=backend,MAP_CPU_THREADS='4',
                   MAP_CPU_PROFILE='1',MAP_CPU_RASTER_PREFETCH='auto',MAP_GPU_BACKEND='vulkan',
                   MAP_GPU_VENDOR='any',MAP_REQUIRE_HARDWARE_GPU='0',
                   MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0',MAP_BIND=f'127.0.0.1:{port}',
                   MAP_PROJECTS_DIR=str(out/(name+'-projects')),MAP_PATTERNS_DIR=str(out/(name+'-symbols')),
                   RUST_LOG='info',LP_NUM_THREADS='4')
        self.stream=self.log.open('wb')
        self.proc=subprocess.Popen([str(binary)],cwd=config.parent,env=env,stdout=self.stream,stderr=subprocess.STDOUT)
        try:
            for _ in range(300):
                if self.proc.poll() is not None:break
                try:
                    self.health=health(self.base)
                    assert self.health['backend']==backend,identity(self.health)
                    if backend=='gpu':assert self.health['software'] and not self.health['hardware_confirmed'],identity(self.health)
                    return
                except OSError:time.sleep(.1)
            raise RuntimeError(f'{name} not ready')
        except BaseException:
            self.close()
            raise
    def close(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            try:self.proc.wait(timeout=10)
            except subprocess.TimeoutExpired:self.proc.kill();self.proc.wait()
        self.stream.close()
    def request(self,path):
        rec,raw=request(self.base,path)
        with self.log.open('rb') as f:
            f.seek(self.offset);log=f.read();self.offset=f.tell()
        rec['stages']=parse_profiles(log.decode(errors='replace'))
        return rec,raw

def summary(records):
    result={k:stats([r['ms'] for r in v]) for k,v in records.items()}
    for key in ('cold','warm'):
        p=[x for r in records[key] for x in r.get('stages',[]) if x['kind']=='CPU_COMPOSITE_PROFILE']
        if p:
            result[key]['stages_p50_ms']={k:stats([v[k] for v in p if k in v])['p50_ms'] for k in p[0] if k.endswith('_ms')}
        png=[x['png_ms'] for r in records[key] for x in r.get('stages',[]) if x['kind']=='CPU_PNG_PROFILE']
        if png:result[key]['png_p50_ms']=stats(png)['p50_ms']
    return result

def pair(args):
    out=args.out;out.mkdir(parents=True,exist_ok=True)
    config=json.loads(args.config.read_text())
    cx,cy=tile(args.zoom,args.lon,args.lat)
    results={}
    for backend in ('cpu','gpu') if args.software else ('cpu',):
        servers={}
        try:
            for name,binary in [('baseline',args.baseline),('candidate',args.candidate)]:
                servers[name]=Server(binary,args.config,backend,out,backend+'-'+name)
            ids=layers(servers['baseline'].base,args.zoom)
            assert ids==layers(servers['candidate'].base,args.zoom) and ids
            scenarios={'all':ids}
            if not args.region:
                raster={l['id'] for l in config['layers'] if l['kind'] in ('raster','hillshade')}
                scenarios['vector']=[i for i in ids if i not in raster]
            per_backend={}
            for scenario,selected in scenarios.items():
                records={n:{'cold':[],'warm':[]} for n in servers}
                for i,(dx,dy) in enumerate([(x,y) for y in (-1,0,1) for x in (-1,0,1)]):
                    path=xyz(selected,args.zoom,cx+dx,cy+dy,backend);images={}
                    for n in (['baseline','candidate'] if i%2==0 else ['candidate','baseline']):
                        rawrec,raw=servers[n].request(path);warm,again=servers[n].request(path)
                        assert rawrec['cache']=='MISS' and warm['cache']=='HIT',(backend,scenario,n,rawrec,warm)
                        assert raw==again
                        records[n]['cold'].append(rawrec);records[n]['warm'].append(warm);images[n]=raw
                    assert images['baseline']==images['candidate'],('encoded XYZ mismatch',backend,scenario,dx,dy)
                    if i==4:
                        im=Image.open(io.BytesIO(images['candidate'])).convert('RGBA')
                        assert im.size==(256,256) and im.getchannel('A').getbbox()
                        (out/f'{backend}-{scenario}.png').write_bytes(images['candidate'])
                path=wms(selected,args.zoom,cx+2,cy-1,backend)
                # Same WMS input before and after; timings are a single
                # parity request, not the nine-sample XYZ percentile.
                wms_results={}
                for n in servers:
                    rec,raw=servers[n].request(path);wms_results[n]=(rec,raw)
                assert wms_results['baseline'][1]==wms_results['candidate'][1],('encoded WMS mismatch',backend,scenario)
                im=Image.open(io.BytesIO(wms_results['candidate'][1]))
                assert im.size==(512,512)
                (out/f'{backend}-{scenario}-wms.png').write_bytes(wms_results['candidate'][1])
                per_backend[scenario]=dict(summary={n:summary(v) for n,v in records.items()},
                    records=records,wms={n:r[0] for n,r in wms_results.items()},exact_png=True)
            results[backend]=dict(adapters={n:identity(s.health) for n,s in servers.items()},scenarios=per_backend)
        finally:
            for s in servers.values():s.close()
    result=dict(region=args.region,position=[args.lon,args.lat,args.zoom],cpu_workers=4,logical_cpus=os.cpu_count(),
                affinity_cpus=len(os.sched_getaffinity(0)) if hasattr(os,'sched_getaffinity') else None,
                results=results,physical_gpu=False)
    (out/'profile.json').write_text(json.dumps(result,indent=2))
    brief={b:{s:v['summary'] for s,v in x['scenarios'].items()} for b,x in results.items()}
    print('RENDER_PAIR',json.dumps(dict(region=args.region,adapters={b:x['adapters'] for b,x in results.items()},
                summary=brief,exact_png=True)),flush=True)

def remote(args):
    base=args.base.rstrip('/');h=health(base)
    assert h['backend'] in ('cuda','gpu') and h['hardware_confirmed'] and not h['software'],identity(h)
    ids=layers(base,args.zoom)
    if args.layers:
        ids=args.layers.split(',')
        assert ids and set(ids)<=set(layers(base,args.zoom))
    cx,cy=tile(args.zoom,args.lon,args.lat)
    records={n:{'cold':[],'warm':[]} for n in ('cpu','gpu')};diff=[]
    # Distinct renderer cache keys; refuse already-warm requests rather than
    # clearing any working cache/project or restarting the user's server.
    for i,(dx,dy) in enumerate([(x,y) for y in (-1,0,1) for x in (-1,0,1)]):
        images={}
        for renderer in (['cpu','gpu'] if i%2==0 else ['gpu','cpu']):
            path=xyz(ids,args.zoom,cx+dx,cy+dy,renderer)
            cold,raw=request(base,path);warm,again=request(base,path)
            assert cold['cache']=='MISS' and warm['cache']=='HIT',('Choose an uncached area in a separate test instance',renderer,cold,warm)
            assert raw==again
            records[renderer]['cold'].append(cold);records[renderer]['warm'].append(warm)
            images[renderer]=Image.open(io.BytesIO(raw)).convert('RGBA').tobytes()
        diff.append(sum(a!=b for a,b in zip(images['cpu'],images['gpu'])))
    print(json.dumps(dict(adapter=identity(h),position=[args.lon,args.lat,args.zoom],layers=ids,
        summary={n:summary(v) for n,v in records.items()},cpu_gpu_rgba_different_channels=diff),indent=2))

if __name__=='__main__':
    p=argparse.ArgumentParser();sub=p.add_subparsers(dest='mode',required=True)
    a=sub.add_parser('pair');a.add_argument('baseline',type=lambda x:pathlib.Path(x).resolve());a.add_argument('candidate',type=lambda x:pathlib.Path(x).resolve())
    a.add_argument('config',type=lambda x:pathlib.Path(x).resolve());a.add_argument('out',type=lambda x:pathlib.Path(x).resolve())
    a.add_argument('--region',action='store_true');a.add_argument('--software',action='store_true')
    b=sub.add_parser('remote');b.add_argument('base');b.add_argument('--layers')
    for s in (a,b):
        s.add_argument('--lon',type=float,default=37.618);s.add_argument('--lat',type=float,default=54.193);s.add_argument('--zoom',type=int,default=15)
    args=p.parse_args()
    if args.mode=='pair':pair(args)
    else:remote(args)
