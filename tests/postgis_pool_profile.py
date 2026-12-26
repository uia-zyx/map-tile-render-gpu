"""Paired release HTTP benchmark of an actual isolated regional PostGIS DB.
Warm connection before timing cold (PNG MISS, query TTL=0) maps; identical
styles, input BBOX, CPU settings, dataset and exact old/new PNG/WMS. No timing
threshold, no external/user DB modification.
"""
import json,os,pathlib,socket,subprocess,sys,time,urllib.request
from urllib.parse import urlencode
from cpu_render_profile import tile,bbox,stats,parse_profiles

baseline,candidate,config,out=(pathlib.Path(x).resolve() for x in sys.argv[1:])
out.mkdir(parents=True,exist_ok=True)
class Server:
    def __init__(self,binary,name):
        with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
        self.base=f'http://127.0.0.1:{port}';self.log=out/(name+'.log');self.offset=0
        env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_REGION_DSN'}
        env.update(MAP_CONFIG=str(config),MAP_RENDERER='cpu',MAP_CPU_THREADS='4',MAP_CPU_PROFILE='1',
                   MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0',MAP_POSTGIS_POOL='0' if name=='baseline' else '1',
                   MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(out/(name+'-projects')),
                   MAP_PATTERNS_DIR=str(out/(name+'-symbols')),RUST_LOG='info')
        self.stream=self.log.open('wb')
        self.proc=subprocess.Popen([str(binary)],cwd=config.parent,env=env,stdout=self.stream,stderr=subprocess.STDOUT)
        try:
            for _ in range(300):
                if self.proc.poll() is not None:break
                try:
                    h=self.get('/healthz')[1]
                    assert json.loads(h)['backend']=='cpu'
                    return
                except OSError:time.sleep(.1)
            raise RuntimeError(f'{name} not ready')
        except BaseException:self.close();raise
    def close(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            try:self.proc.wait(timeout=10)
            except subprocess.TimeoutExpired:self.proc.kill();self.proc.wait()
        self.stream.close()
    def get(self,path):
        start=time.perf_counter()
        with urllib.request.urlopen(self.base+path,timeout=120) as r:
            raw=r.read();cache=r.headers.get('x-map-cache')
        elapsed=(time.perf_counter()-start)*1000
        with self.log.open('rb') as f:
            f.seek(self.offset);log=f.read();self.offset=f.tell()
        return dict(ms=elapsed,cache=cache,stages=parse_profiles(log.decode(errors='replace'))),raw
servers={}
try:
    for name,binary in [('baseline',baseline),('candidate',candidate)]:servers[name]=Server(binary,name)
    lon,lat,z=37.62,54.19,15;cx,cy=tile(z,lon,lat)
    ids=[v['id'] for v in json.loads(servers['baseline'].get('/layers')[1]) if v['visible'] and v['min_zoom']<=z<=v['max_zoom']]
    assert ids==[v['id'] for v in json.loads(servers['candidate'].get('/layers')[1]) if v['visible'] and v['min_zoom']<=z<=v['max_zoom']] and ids
    q=dict(layers=','.join(ids),renderer='cpu',buffer=4,priorities=','.join(map(str,range(len(ids)))))
    def xyz(dx,dy):return f'/composite/{z}/{cx+dx}/{cy+dy}.png?'+urlencode(q)
    # Connection setup before measuring cold (distinct PNG) tiles.
    warmup={name:s.get(xyz(3,-2))[1] for name,s in servers.items()};assert warmup['baseline']==warmup['candidate']
    records={n:{'cold':[],'warm':[]} for n in servers}
    for i,(dx,dy) in enumerate([(x,y) for y in (-1,0,1) for x in (-1,0,1)]):
        path=xyz(dx,dy);images={}
        for name in (['baseline','candidate'] if i%2==0 else ['candidate','baseline']):
            rec,raw=servers[name].get(path);warm,again=servers[name].get(path)
            assert rec['cache']=='MISS' and warm['cache']=='HIT' and raw==again
            records[name]['cold'].append(rec);records[name]['warm'].append(warm);images[name]=raw
        assert images['baseline']==images['candidate'],('encoded map mismatch',dx,dy)
        if i==4:(out/'regional.png').write_bytes(images['candidate'])
    path='/wms?'+urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,bbox(z,cx+2,cy-1,2))),WIDTH=512,HEIGHT=512,LAYERS=','.join(ids),STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,PRIORITIES=q['priorities'],renderer='cpu'))
    wms={name:s.get(path) for name,s in servers.items()};assert wms['baseline'][1]==wms['candidate'][1]
    (out/'wms.png').write_bytes(wms['candidate'][1])
    summary={}
    for name,recs in records.items():
        cold=recs['cold'];p=[p for r in cold for p in r['stages'] if p['kind']=='CPU_COMPOSITE_PROFILE']
        assert len(p)==len(cold)
        summary[name]=dict(cold=stats([r['ms'] for r in cold]),warm=stats([r['ms'] for r in recs['warm']]),
            stage_p50_ms={k:stats([x[k] for x in p if k in x])['p50_ms'] for k in p[0] if k.endswith('_ms')},
            wms_ms=wms[name][0]['ms'])
    result=dict(position=[lon,lat,z],summary=summary,records=records,exact_png_and_wms=True,result_cache_ttl=0,
                cpu_workers=4,logical_cpus=os.cpu_count())
    (out/'profile.json').write_text(json.dumps(result,indent=2))
    print('POSTGIS_POOL_PROFILE',json.dumps(dict(position=result['position'],summary=summary,exact_png_and_wms=True)),flush=True)
finally:
    for server in servers.values():server.close()
