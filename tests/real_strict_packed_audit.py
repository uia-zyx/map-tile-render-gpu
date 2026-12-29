"""Paired actual Tula strict-parent HTTP audit; exact main A / candidate B / A.
Only public OSM fixture; no operator project or physical GPU.
"""
import argparse,collections,concurrent.futures,hashlib,json,math,statistics,subprocess,time
from pathlib import Path
from urllib.request import Request,urlopen
from urllib.error import HTTPError,URLError
p=argparse.ArgumentParser();p.add_argument('base');p.add_argument('phase',choices=['cold','warm','corrupt','direct','compare']);p.add_argument('out',type=Path);p.add_argument('--db');p.add_argument('--renderer');a=p.parse_args();a.out.mkdir(parents=True,exist_ok=True)
project='/api/projects/ci-performance';lon,lat=37.62,54.19
zooms=(15,16,17,18,20,22);variants=('base-a','candidate','base-b')
def quant(xs):
    xs=sorted(xs);return {'n':len(xs),'p50_ms':statistics.median(xs),'p95_ms':xs[math.ceil(.95*len(xs))-1],'max_ms':xs[-1]}
if a.phase=='compare':
    oracle=json.loads((a.out/'direct'/'direct.json').read_text())
    hashes={tuple(r['xyz']):r for r in oracle['rows']};assert len(hashes)==len(zooms)
    result={'variants':{},'mismatch':[],'incomplete':[]};count=0
    for v in variants:
        phases={k:json.loads((a.out/v/(k+'.json')).read_text()) for k in ('cold','warm')}
        result['variants'][v]={}
        for phase,d in phases.items():
            for r in d['rows']:
                o=hashes[tuple(r['xyz'])]
                if r['status']==o['status']==200 and not r['partial'] and not o['partial']:
                    if r['sha256']!=o['sha256']:result['mismatch'].append([v,phase,r['name'],r['sha256'],o['sha256']])
                    else:count+=1
                else:result['incomplete'].append([v,phase,r['name'],r['status'],r.get('code'),r.get('layer')])
                assert r['cache']!='HIT',('unexpected PNG hit',v,phase,r)
            assert d['sql'].get('child',0)==0,(v,phase,d['sql'])
            if phase=='warm':assert d['sql'].get('parent',0)==0,(v,phase,d['sql'])
            if v=='candidate':
                assert not any(e.get('packed_pages',0) for e in d['page_events'] if e['xyz'][0]<20),('unexpected low zoom packed usage',v,phase)
                assert any(e.get('packed_pages',0) for e in d['page_events'] if e['xyz'][0]>=20),('no high zoom packed usage',v,phase)
            result['variants'][v][phase]={'groups':d['groups'],'sql':d['sql'],'resource':d['resource'],'parent':d['health_after'],'page_stats':d['page_stats']}
    for v in variants:
        p=result['variants'][v]
        disk=p['warm']['parent']['disk']
        if v=='candidate':
            assert disk['packed_enabled'] and disk['packed_hits']>0 and disk['packed_read_bytes']>0,disk
            assert p['cold']['parent']['disk']['packed_written_bytes']>0,p['cold']['parent']['disk']
        else:assert not disk['packed_enabled'] and disk['packed_hits']==0,disk
    damaged=json.loads((a.out/'corrupt'/'corrupt.json').read_text())
    for r in damaged['rows']:
        o=hashes[tuple(r['xyz'])]
        assert r['status']==o['status']==200 and not r['partial'] and r['sha256']==o['sha256'],('corrupt packed must recover exactly from raw',r,o)
        count+=1
    assert damaged['sql'].get('child',0)==0 and damaged['sql'].get('parent',0)==0 and damaged['health_after']['disk']['packed_errors']>0,damaged['health_after']
    result['corrupt_fallback']={'sql':damaged['sql'],'parent':damaged['health_after'],'rows':len(damaged['rows'])}
    result['matched_exact_png']=count
    (a.out/'paired-summary.json').write_text(json.dumps(result,indent=2))
    brief={}
    for v,ph in result['variants'].items():
        brief[v]={k:{'sql':p['sql'],'resource':p['resource'],'groups':{n:{'latency':g['latency'],'throughput':g['throughput'],'resource':g['resource']} for n,g in p['groups'].items()},'page_stats':p['page_stats']} for k,p in ph.items()}
    print('PAGED_CANONICAL_RESULT',json.dumps({'matched':count,'incomplete':result['incomplete'],'mismatch':result['mismatch'],'variants':brief})[:25000],flush=True)
    assert not result['mismatch'] and not result['incomplete'],(result['mismatch'],result['incomplete'])
    raise SystemExit
assert a.db and a.renderer
def fetch(path,body=None):
    req=Request(a.base+path,data=None if body is None else json.dumps(body).encode(),method='GET' if body is None else 'POST',headers={'Content-Type':'application/json'})
    start=time.perf_counter()
    try:
        try:r=urlopen(req,timeout=100)
        except HTTPError as e:r=e
        with r:return r.code,{k.lower():v for k,v in r.headers.items()},r.read(),(time.perf_counter()-start)*1000
    except (TimeoutError,URLError,ConnectionError):return 0,{},b'',(time.perf_counter()-start)*1000
def obj(path):
    code,_,data,_=fetch(path);assert code==200,(path,code);return json.loads(data)
def pg(sql):
    return subprocess.check_output(['docker','exec','-i',a.db,'psql','-XAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','regional'],input=sql,text=True,timeout=90).strip()
def db():
    q="""SELECT coalesce(json_agg(s),'[]'::json) FROM (SELECT queryid::text,CASE WHEN query LIKE '%planet_osm_%' AND query LIKE '%WITH search AS%' THEN CASE WHEN query LIKE '%postgis_geos_version%' THEN 'parent' ELSE 'child' END ELSE 'other' END AS class,calls,total_exec_time FROM pg_stat_statements WHERE dbid=(SELECT oid FROM pg_database WHERE datname=current_database()) AND userid=(SELECT oid FROM pg_roles WHERE rolname='region_reader')) s;"""
    return {r['queryid']:r for r in json.loads(pg(q))}
def delta(before,after):
    out=collections.Counter()
    for id,r in after.items():out[r['class']]+=r['calls']-before.get(id,{}).get('calls',0)
    return dict(out)
def tile(z):
    n=2**z;return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)*n/2)
def active(z):
    return [l for l in layers if l['visible'] and l['opacity']>0 and l['min_zoom']<=z<=l['max_zoom']]
def render(task):
    name,z=task;x,y=tile(z);selected=active(z)
    body={'layers':[{'id':l['id']} for l in selected],'renderer':'cpu','recover_sources':True}
    ix=next(i for i,l in enumerate(selected)if l['kind']=='postgis' and l.get('style'))
    body['layers'][ix]['style']=selected[ix]['style']
    code,heads,raw,ms=fetch(project+f'/composite/{z}/{x}/{y}.png',body)
    if code==200:assert raw.startswith(bytes.fromhex("89504e470d0a1a0a"))
    try:err=json.loads(raw) if code not in (0,200) else {}
    except ValueError:err={}
    error=err.get('error',{}) if isinstance(err.get('error'),dict) else err
    return {'name':name,'xyz':[z,x,y],'status':code,'partial':heads.get('x-map-partial','').lower()=='true','cache':heads.get('x-map-cache'),'request_id':int(heads['x-map-request-id']) if 'x-map-request-id' in heads else None,'sha256':hashlib.sha256(raw).hexdigest()if code==200 else None,'ms':ms,'code':error.get('code'),'layer':error.get('layer')or error.get('layer_id'),'layers':len(selected)}
def health():return obj(project+'/healthz')['postgis_query_cache']['parent']
h=health();layers=obj(project+'/layers')
if a.phase=='direct':assert not h['enabled']
else:
    assert h['interactive_policy']=='strict' and h['regional_auto']=='strict_managed' and h['strict_anchor']==14 and h['strict_min_zoom']==15
    assert h['disk']['packed_enabled']==(a.out.name in ('candidate','corrupt')),h['disk']
def resource_snapshot():
    # Cgroup v2 is standard on hosted Ubuntu. File/process I/O as supplementary counters.
    # Do not silently use fabricated zeros if a counter is unavailable.
    raw=subprocess.check_output(['docker','exec',a.renderer,'sh','-c','for f in /sys/fs/cgroup/cpu.stat /sys/fs/cgroup/memory.current /sys/fs/cgroup/memory.peak /sys/fs/cgroup/io.stat /proc/1/io /proc/1/status; do printf "\\n@%s\\n" "$f"; cat "$f" 2>/dev/null || true; done'],text=True,timeout=10)
    r={}
    for section in raw.split('\n@')[1:]:
        name,_,data=section.partition('\n')
        if name.endswith('cpu.stat'):
            r.update({k:int(v) for line in data.splitlines() if len(line.split())==2 for k,v in [line.split()] if k in ('usage_usec','user_usec','system_usec','nr_throttled','throttled_usec')})
        elif name.endswith(('memory.current','memory.peak')) and data.strip().isdigit():r[name.rsplit('/',1)[1]]=int(data.strip())
        elif name.endswith('io.stat'):
            if data.strip():
                for line in data.splitlines():
                    for token in line.split()[1:]:
                        k,v=token.split('=',1)
                        if k in ('rbytes','wbytes','rios','wios'):r[k]=r.get(k,0)+int(v)
        elif name.endswith('/io'):
            for line in data.splitlines():
                k,_,v=line.partition(':')
                if k in ('rchar','wchar','syscr','syscw','read_bytes','write_bytes'):r['proc_'+k]=int(v)
        elif name.endswith('status'):
            for line in data.splitlines():
                if line.startswith(('VmRSS:','VmHWM:','Threads:')):
                    k,v,*_=line.split()
                    r[k[:-1]]=int(v)
    return r
def resource_delta(before,after):
    gauge={'memory.current','memory.peak','VmRSS','VmHWM','Threads'}
    return {k:([before[k],v] if k in gauge else v-before[k]) for k,v in after.items() if k in before}

rows=[];groups={};start_db=db();start_resource=resource_snapshot()
def run(name,tasks,concurrency):
    before_db=db();before_resources=resource_snapshot();start=time.perf_counter()
    if concurrency==1:r=list(map(render,tasks))
    else:
        with concurrent.futures.ThreadPoolExecutor(concurrency) as pool:r=list(pool.map(render,tasks))
    elapsed=time.perf_counter()-start;after_resource=resource_snapshot();after_db=db()
    groups[name]={'latency':quant([v['ms'] for v in r]),'throughput':len(r)/max(.001,elapsed),'wall_seconds':elapsed,'sql':delta(before_db,after_db),'resource':resource_delta(before_resources,after_resource),'status':dict(collections.Counter(v['status'] for v in r))}
    rows.extend(r);print('PAGED_PHASE',a.phase,name,json.dumps(groups[name]),flush=True)
if a.phase in ('cold','direct','corrupt'):
    for z in (18,20,22) if a.phase=='corrupt' else zooms:run(f'{a.phase}-z{z}',[(f'{a.phase}-z{z}',z)],1)
else:
    for z in zooms:run(f'warm-z{z}',[(f'warm-z{z}-{i}',z) for i in range(5)],1)
    for i,n in enumerate((1,2,4,8,16,16,8,4,2,1)):
        run(f'load-{i}-{n}',[(f'load-{i}-{j}',zooms[j%len(zooms)]) for j in range(16)],n)
# Extract actual trace values, not estimated stage timings.
by_id={r['request_id']:r for r in rows if r['request_id'] is not None};stage=collections.defaultdict(list);events=[]
for line in subprocess.check_output(['docker','logs',a.renderer],stderr=subprocess.STDOUT,text=True,timeout=60).splitlines():
    try:f=json.loads(line).get('fields',{})
    except ValueError:continue
    r=by_id.get(f.get('request_id'));message=f.get('message')
    if r is None:continue
    if message=='strict_parent_paged_selected':
        e={k:f[k] for k in ('pages','read_pages','packed_pages','bytes','read_bytes','disk_ms','verify_ms','selection_ms','order_ms') if k in f};e['xyz']=r['xyz'];e['name']=r['name'];events.append(e)
        for k,v in e.items():
            if k.endswith('_ms'):stage[k].append(v)
    elif message=='strict_parent_result' and f.get('layer')=='buildings':stage['buildings_source_ms'].append(f['elapsed_ms'])
    elif message=='composite_stages':
        for k in ('source_wait_ms','geometry_ms','rasterize_ms','duration_ms'):
            if k in f:stage['composite_'+k].append(f[k])
    elif message=='stage' and f.get('stage')=='composite_png':stage['png_ms'].append(f['duration_ms'])
result={'phase':a.phase,'sql':delta(start_db,db()),'resource':resource_delta(start_resource,resource_snapshot()),'groups':groups,'rows':rows,'health_after':health(),'page_stats':{k:quant(v) for k,v in stage.items() if v},'page_events':events}
(a.out/(a.phase+'.json')).write_text(json.dumps(result,indent=2))
print('PAGED_PHASE_RESULT',a.phase,'SQL',result['sql'],'rows',len(rows),'page_stats',result['page_stats'],flush=True)
