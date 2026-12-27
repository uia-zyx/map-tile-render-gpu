"""Paired exact real Tula preview, same renderer binary with scene cache off/on.
Source-query cache on; final PNG cache bypassed by explicit style overrides.
Disposable CI DB only; no source updates, indexing or external data export.
"""
import argparse,hashlib,json,math,statistics,subprocess,time,urllib.request
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('base');p.add_argument('mode',choices=('off','on','compare'));p.add_argument('out',type=Path);p.add_argument('--phase',type=int);p.add_argument('--renderer');p.add_argument('--db');a=p.parse_args();a.out.mkdir(parents=True,exist_ok=True)
project='/api/projects/ci-soviet-civil'
def median(v):return statistics.median(v)
def sha(raw):return hashlib.sha256(raw).hexdigest()
if a.mode=='compare':
    phases=[json.loads((a.out/f'phase-{i}.json').read_text()) for i in range(1,5)]
    assert [r['mode'] for r in phases]==['off','on','on','off'];assert len({r['sha256'] for r in phases})==1
    assert all((a.out/f'phase-{i}.png').read_bytes()==(a.out/'phase-1.png').read_bytes() for i in range(2,5))
    def summary(mode):
        rows=[v for r in phases if r['mode']==mode for v in r['warm']];colds=[r['cold'] for r in phases if r['mode']==mode]
        return {'warm_medians':{k:median([v[k] for v in rows]) for k in rows[0] if k!='request_id'},'cold_medians':{k:median([v[k] for v in colds]) for k in colds[0] if k!='request_id'},'warm':rows,'cold':colds}
    result={'geography':'Tula, Russia; checksummed small real extract, not user DB','tile':phases[0]['tile'],'layers':phases[0]['layers'],'sha256':phases[0]['sha256'],'attribution':phases[0]['attribution'],'off':summary('off'),'on':summary('on'),'mode_order':['off','on','on','off'],'note':'Cold application cache, same warm DB across crossover. Scene decode sums concurrent layer elapsed durations, not critical-path wall time. HTTP full PNG measures wall time. No final PNG cache and no parent blocks; raw query-cache HITs for all warm measurements.'}
    assert result['on']['warm_medians']['scene_hits']>0 and result['off']['warm_medians']['scene_hits']==0
    assert result['on']['warm_medians']['sql_calls']==result['off']['warm_medians']['sql_calls']==0
    (a.out/'comparison.json').write_text(json.dumps(result,indent=2));print('REAL TULA SCENE CACHE COMPARISON',json.dumps({k:v if k not in ('off','on') else {x:y for x,y in v.items() if x.endswith('medians')} for k,v in result.items()}));raise SystemExit(0)
assert a.phase in (1,2,3,4) and a.renderer and a.db

def request(path,body=None):
    req=urllib.request.Request(a.base+path,data=None if body is None else json.dumps(body).encode(),method='GET' if body is None else 'POST',headers={'Content-Type':'application/json'})
    with urllib.request.urlopen(req,timeout=180) as r:return r.headers,r.read()
def obj(path):return json.loads(request(path)[1])
def health():return obj(project+'/healthz')['postgis_query_cache']
def sql_calls():return int(subprocess.check_output(['docker','exec',a.db,'psql','-XAt','-U','postgres','-d','regional','-c',"SELECT COALESCE(sum(calls),0)::bigint FROM pg_stat_statements WHERE dbid=(SELECT oid FROM pg_database WHERE datname=current_database()) AND userid=(SELECT oid FROM pg_roles WHERE rolname='region_reader') AND query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query LIKE '%planet_osm_%'"],text=True).strip())

def timings(rid):
    log=subprocess.check_output(['docker','logs',a.renderer],stderr=subprocess.STDOUT,text=True);scene=[];full=None;vector=[];cache=[]
    for line in log.splitlines():
        try:row=json.loads(line)
        except ValueError:continue
        f=row.get('fields',{});
        if row.get('target')!='map_observability' or f.get('request_id')!=rid:continue
        if f.get('message')=='request_complete' and f.get('operation')=='composite_preview':full=f['duration_ms'];assert f['status']==200
        if f.get('stage')=='scene_decode':scene.append(f)
        if f.get('stage')=='vector_source':vector.append(f)
        if f.get('stage')=='composite_cache':cache.append(f)
    assert full is not None and scene and all(v['outcome']=='bypass' for v in cache),(rid,full,len(scene),cache)
    return {'renderer_full_png_ms':full,'scene_decode_sum_ms':sum(v['duration_ms'] for v in scene),'vector_source_sum_ms':sum(v['duration_ms'] for v in vector),'scene_stage_hits':sum(v['outcome']=='hit' for v in scene)}

h=obj(project+'/healthz');assert 'OpenStreetMap' in h['attribution'];q=health();assert q['mode']=='read-write' and not q['parent']['enabled'] and q['scenes']['enabled']==(a.mode=='on');assert not h['disk_tile_cache']['enabled'] and not h['raster_source_cache']['enabled']
z=17;n=1<<z;lon,lat=37.62,54.19;x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
visible=[l for l in obj(project+'/layers') if l['visible'] and l['opacity']>0 and l['min_zoom']<=z<=l['max_zoom']];assert sum(l['kind']=='postgis' for l in visible)>=8
body={'layers':[{'id':l['id'],'opacity':l['opacity']} for l in visible],'renderer':'cpu','priorities':list(range(len(visible)))};path=project+f'/composite/{z}/{x}/{y}.png'

def render():
    before=health();native=sql_calls();start=time.perf_counter();headers,raw=request(path,body);elapsed=(time.perf_counter()-start)*1000;end=health();calls=sql_calls()-native;rid=int(headers['x-map-request-id']);t=timings(rid)
    assert headers['x-map-cache']=='MISS' and not headers.get('x-map-partial') and calls==end['queries_started']-before['queries_started']
    assert end['bytes_all_scopes']<=end['max_bytes_all_scopes'] and end['scenes']['accounted_bytes']<=end['scenes']['max_bytes_per_scope']
    return raw,{'request_id':rid,'client_full_png_ms':elapsed,'sql_calls':calls,'raw_hits':end['hits']-before['hits'],'scene_hits':end['scenes']['hits']-before['scenes']['hits'],'scene_charge_bytes':end['scenes']['accounted_bytes'],**t}
raw,cold=render();assert cold['sql_calls']>0 and cold['scene_hits']==0,cold
warm=[]
for _ in range(5):
    again,rec=render();assert again==raw and rec['sql_calls']==0 and rec['raw_hits']>=8,rec
    assert rec['scene_hits']==rec['scene_stage_hits'] and (rec['scene_hits']>0)==(a.mode=='on'),rec;warm.append(rec)
(a.out/f'phase-{a.phase}.png').write_bytes(raw);(a.out/f'phase-{a.phase}.json').write_text(json.dumps({'phase':a.phase,'mode':a.mode,'tile':[z,x,y],'layers':[l['id'] for l in visible],'sha256':sha(raw),'attribution':h['attribution'],'cold':cold,'warm':warm},indent=2));print('TULA SCENE PROFILE',a.phase,a.mode,cold,warm)
