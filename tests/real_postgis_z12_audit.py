"""Real full public Tula OSM dataset audit, isolated native release Docker HTTP.
Not the operator's DB or physical GPU. No schema/index changes to map data.
Latency quantiles are nearest-rank observations (sample counts included).
Actual DB durations are sums of statement execution/planning, not wall time.
"""
import argparse, collections, concurrent.futures, hashlib, json, math, os, re, statistics, subprocess, time
from pathlib import Path
from urllib.request import Request,urlopen
from urllib.error import HTTPError,URLError
from urllib.parse import urlencode
p=argparse.ArgumentParser();p.add_argument('base');p.add_argument('phase',choices=['prime','first','repeat','direct','load','load-scene','compare']);p.add_argument('out',type=Path);p.add_argument('--policy',choices=['z14','z12','direct'],required=True);p.add_argument('--db');p.add_argument('--renderer');a=p.parse_args();a.out.mkdir(parents=True,exist_ok=True)
project='/api/projects/ci-performance';lon,lat=37.62,54.19

def quant(v):
    if not v:return None
    xs=sorted(v);return dict(n=len(xs),p50_ms=statistics.median(xs),p95_ms=xs[max(0,math.ceil(.95*len(xs))-1)],max_ms=max(xs))
def summarize(rows,seconds):
    complete=[r for r in rows if r['status']==200 and not r['partial']]
    return dict(n=len(rows),full_200=len(complete),partial_200=sum(r['status']==200 and r['partial'] for r in rows),http_500=sum(r['status']==500 for r in rows),http_503=sum(r['status']==503 for r in rows),http_status=dict(collections.Counter(str(r['status']) for r in rows)),latency_all=quant([r['ms'] for r in rows]),latency_complete=quant([r['ms'] for r in complete]),complete_throughput_per_s=len(complete)/max(.001,seconds),offered_completed_per_s=len(rows)/max(.001,seconds),cache=dict(collections.Counter(r.get('cache') or 'none' for r in rows)))

anchor=12 if a.policy=='z12' else 14
def tasks_load():
    # Identical 16 distinct center-neighbor tiles for every policy/worker count.
    return [task(f'load-{i}',18,dx,dy) for i,(dx,dy) in enumerate([(x,y) for y in range(-1,3) for x in range(-1,3)])]
def tasks_quadrants():
    for parent,zs in [(12,(13,18,22)),(14,(15,18,22))]:
        x,y=tile(parent)
        for z in zs:
            stride=1<<(z-parent-1)
            for i,(dx,dy) in enumerate(((0,0),(1,0),(0,1),(1,1))):
                name=f'quadrant-{parent}-{z}-{i}'
                yield (name,z,(x<<(z-parent))+dx*stride+(stride//2),(y<<(z-parent))+dy*stride+(stride//2))
if a.phase=='compare':
    files={f.stem:json.loads(f.read_text()) for f in a.out.glob('phase-*.json')}
    expected={'phase-direct-direct'}|{f'phase-{policy}-{phase}' for policy in ('z14','z12') for phase in ('prime','first','repeat','load','load-scene')}
    assert expected<=files.keys(),('missing',sorted(expected-files.keys()))
    direct={tuple(r['xyz']):r for r in files['phase-direct-direct']['rows']}
    assert len({json.dumps(q['attribute_witness'],sort_keys=True) for q in files.values()})==1,'actual attribute witness differs'
    result={'comparison_source':'Same run full public Tula OSM; CPU HTTP, final PNG bypass, DB/OS warm. z14,18 baseline; 1,4,8,12 candidate logical top band. Resource cpu_usec is cgroup/process sum, not request wall time. Disk physical counters may be zero with OS page cache. Background SQL separated via per-layer outcomes/counters. ', 'commit':os.environ.get('GITHUB_SHA'),'policies':{},'exact_png_mismatches':[],'incomplete':[]}
    def brief(r):
        return {k:r.get(k) for k in ('name','xyz','status','partial','ms','server_ms','composite_stages','stage_sum_ms','source_outcomes','membership_outcomes')}
    for policy in ('z14','z12'):
        out=result['policies'][policy]={}
        for phase in ('prime','first','repeat','load','load-scene'):
            q=files[f'phase-{policy}-{phase}'];rr=q['rows']
            for r in rr:
                x=direct.get(tuple(r['xyz']))
                assert x is not None,('no independent oracle',r['xyz'])
                if r['status']==x['status']==200 and not r['partial'] and not x['partial']:
                    if r['sha256']!=x['sha256']:result['exact_png_mismatches'].append((policy,phase,r['name'],r['xyz'],r['sha256'],x['sha256']))
                else:result['incomplete'].append((policy,phase,r['name'],r['xyz'],r['status'],r['partial'],x['status'],x['partial']))
            assert all(r.get('cache')!='HIT' for r in rr),('final PNG cache served',policy,phase)
            summ=q['summary']
            if phase in ('prime','first','repeat'):
                out[phase]={'rows':[brief(r) for r in rr], 'groups':{k:v for k,v in summ.items() if k.startswith(('vector-','quadrant-'))},'background_attempts':summ.get('background_attempts')}
            else:
                out[phase]={'groups':{k:v for k,v in summ.items() if k.startswith('load-')},'stages':summ['stages']['composite']}
        out['direct_oracle_z18']=brief(next(r for r in files['phase-direct-direct']['rows'] if r['name']=='vector-z18'))
    result['direct']={k:v for k,v in files['phase-direct-direct']['summary'].items() if k.startswith('vector-')}
    (a.out/'z12-comparison.json').write_text(json.dumps(result,indent=2))
    brief_report={}
    for policy,out in result['policies'].items():
        brief_report[policy]={'warmup':out['prime']['groups'].get('vector-warmup'),'z18':[{**next(r for r in out[phase]['rows'] if r['name']=='vector-z18'),'database_delta':out[phase]['groups']['vector-z18']['database_delta'],'source_cache_delta':out[phase]['groups']['vector-z18']['source_cache_delta']} for phase in ('first','repeat')],'load':{phase:{k:{'latency':v['latency_complete'],'throughput':v['complete_throughput_per_s'],'full_200':v['full_200'],'sql':v['database_delta'].get('spatial_render',{}).get('calls',0),'cache':v['source_cache_delta'],'resource':v['resource']} for k,v in out[phase]['groups'].items()} for phase in ('load','load-scene')}}
    print('Z12_FULL_COMPARISON',json.dumps({'policies':brief_report,'incomplete':result['incomplete'],'exact_png_mismatches':result['exact_png_mismatches'],'direct_z18':result['policies']['z12']['direct_oracle_z18']},ensure_ascii=True),flush=True)
    assert not result['exact_png_mismatches'],result['exact_png_mismatches']
    raise SystemExit
assert a.db and a.renderer

def fetch(path,body=None):
    req=Request(a.base+path,data=None if body is None else json.dumps(body).encode(),method='GET' if body is None else 'POST',headers={'Content-Type':'application/json'})
    start=time.perf_counter()
    try:
        try:r=urlopen(req,timeout=100)
        except HTTPError as e:r=e
        with r:status=r.code;headers={k.lower():v for k,v in r.headers.items()};raw=r.read()
        return status,headers,raw,(time.perf_counter()-start)*1000
    except (TimeoutError,URLError,ConnectionError) as e:return 0,{},b'',(time.perf_counter()-start)*1000

def obj(path):
    code,_,data,_=fetch(path);assert code==200,(path,code);return json.loads(data)
def pg(sql):return subprocess.check_output(['docker','exec','-i',a.db,'psql','-XAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','regional'],input=sql,text=True,timeout=90).strip()
def db_snapshot():
    # No query text or credentials in receipt, only aggregate counters for this
    # isolated role/db; parent background traffic is intentionally included.
    raw=pg("""SELECT coalesce(json_agg(s), '[]'::json) FROM (SELECT queryid::text,
      CASE WHEN query LIKE '%planet_osm_%' AND query LIKE '%WITH search AS%' THEN 'spatial_render'
           WHEN query LIKE '%pg_attribute%' OR query LIKE '%information_schema%' OR query LIKE '%pg_class%' THEN 'catalog_metadata'
           ELSE 'other' END AS class,calls,total_exec_time,total_plan_time,rows,shared_blks_hit,shared_blks_read,temp_blks_read,temp_blks_written FROM pg_stat_statements WHERE dbid=(SELECT oid FROM pg_database WHERE datname=current_database()) AND userid=(SELECT oid FROM pg_roles WHERE rolname='region_reader')) s;""")
    return {r['queryid']:r for r in json.loads(raw)}
def delta(before,after):
    out={};fields=['calls','total_exec_time','total_plan_time','rows','shared_blks_hit','shared_blks_read','temp_blks_read','temp_blks_written']
    for id,r in after.items():
        group=out.setdefault(r['class'],dict.fromkeys(fields,0));prior=before.get(id,{})
        for k in fields:group[k]+=r[k]-prior.get(k,0)
    return out

def tile(z):
    n=2**z;return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)*n/2)
def task(name,z,dx=0,dy=0):
    x,y=tile(z);return name,z,max(0,min((1<<z)-1,x+dx)),max(0,min((1<<z)-1,y+dy))
health=obj(project+'/healthz');assert 'OpenStreetMap' in health['attribution'];layers=obj(project+'/layers');assert len(layers)>10
backend=health['backend'];renderer='cpu'
assert backend=='cpu',health
q=health['postgis_query_cache']
if a.phase=='direct':
    assert q['mode']=='off' and not q['parent']['enabled'] and not q['exact_disk']['enabled'] and not q['scenes']['enabled'],q
else:
    expected=[(14,17),(18,22)] if a.policy=='z14' else [(1,3),(4,7),(8,11),(12,22)]
    assert q['mode']=='read-write' and q['parent']['enabled'] and q['parent']['max_zoom']==22 and q['parent']['interactive_policy']=='background' and q['exact_disk']['enabled'] and q['scenes']['enabled']==(a.phase=='load-scene'),q
    assert q['parent']['disk']['available'] and q['exact_disk']['disk']['available'],q
    assert [(b['min_zoom'],b['max_zoom']) for b in q['parent']['bands']]==expected,q
assert not health['disk_tile_cache']['enabled'] and not health['raster_source_cache']['enabled'],health
# This exact saved project's IDs are used for each zoom, not an arbitrary
# query or a new geometry simplification policy.
def visible(z):return [l for l in layers if l['visible'] and l['opacity']>0 and l['min_zoom']<=z<=l['max_zoom']]
def render(t,override=False):
    name,z,x,y=t;ls=visible(z);assert ls
    body={'layers':[{'id':l['id']} for l in ls],'renderer':renderer,'recover_sources':True}
    if override:
        # Deliberately use the exact saved paint; forces preview cache bypass
        # while leaving its geometry/filter inputs and output unchanged.
        ix=next(i for i,l in enumerate(ls) if l['kind']=='postgis' and l.get('style'))
        body['layers'][ix]['style']=ls[ix]['style']
    code,h,raw,ms=fetch(project+f'/composite/{z}/{x}/{y}.png',body)
    if code==200:assert raw.startswith(b'\x89PNG\r\n\x1a\n'),h
    return {'name':name,'xyz':[z,x,y],'status':code,'partial':h.get('x-map-partial','').lower()=='true','cache':h.get('x-map-cache'),'request_id':int(h['x-map-request-id']) if 'x-map-request-id'in h else None,'sha256':hashlib.sha256(raw).hexdigest() if code==200 else None,'bytes':len(raw),'ms':ms,'layers':len(ls)}
def cache_counters(h):
    q=h['postgis_query_cache'];parent=q['parent'];exact=q['exact_disk'];scene=q['scenes'];pd=parent.get('disk') or {};ed=exact.get('disk') or {}
    return {'raw_ram_hits':q['hits'],'queries_started':q['queries_started'],'batch_queries_started':q['batch_queries_started'],'parent_hits':parent['hits'],'parent_ram_hits':parent['ram_hits'],'parent_disk_hits':pd.get('hits',0),'parent_disk_read_bytes':pd.get('session_read_bytes',0),'parent_read_coalesced':pd.get('read_coalesced',0),'parent_complete_blocks':parent['complete_blocks'],'parent_loads_started':parent['loads_started'],'parent_fallbacks':parent['fallbacks'],'exact_disk_hits':exact['hits'],'exact_disk_reads':ed.get('hits',0),'exact_disk_read_bytes':ed.get('session_read_bytes',0),'exact_read_coalesced':ed.get('read_coalesced',0),'exact_disk_writes':exact['writes'],'background_exact_started':parent['background_exact_started'],'background_exact_completed':parent['background_exact_completed'],'background_exact_finished':parent['background_exact_finished'],'scene_hits':scene['hits']}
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
rows=[];summary={}
def group(name,tasks,concurrency=1,override=False,paired=None,require_sql=False):
    cache_before=cache_counters(obj(project+'/healthz')) if override else None
    before=db_snapshot();resources_before=resource_snapshot();start=time.perf_counter()
    if concurrency==1: rr=[render(t,override) for t in tasks]
    else:
        with concurrent.futures.ThreadPoolExecutor(concurrency) as pool:rr=list(pool.map(lambda t:render(t,override),tasks))
    elapsed=time.perf_counter()-start;resources_after=resource_snapshot();after=db_snapshot()
    stats=summarize(rr,elapsed);stats['resource']=resource_delta(resources_before,resources_after);stats['database_delta']=delta(before,after);stats['wall_seconds']=elapsed;summary[name]=stats;rows.extend(rr)
    if override:
        cache_after=cache_counters(obj(project+'/healthz'))
        stats['source_cache_delta']={k:cache_after[k]-cache_before[k] for k in cache_after}
        assert all(r.get('cache')!='HIT' for r in rr),('final PNG cache unexpectedly served a preview',name,rr)
    if require_sql:assert stats['database_delta'].get('spatial_render',{}).get('calls',0)>0,('cold workload made no spatial SQL calls',name,stats)
    if paired:
        assert len(rr)==len(paired)
        for r,q in zip(rr,paired):
            assert r['xyz']==q['xyz'],(name,r,q)
            if r['status']==q['status']==200 and not r['partial'] and not q['partial']:assert r['sha256']==q['sha256'],(name,r,q)
    print('AUDIT_PHASE',a.phase,name,json.dumps(stats),flush=True);return rr

if a.phase=='prime':
    group(f'vector-z{anchor}',[task(f'vector-z{anchor}',anchor)],override=True,require_sql=True)
    before=db_snapshot();resources_before=resource_snapshot();started=time.monotonic();end=started+49
    while True:
        parent=obj(project+'/healthz')['postgis_query_cache']['parent']
        if parent['background_drained']>0 or time.monotonic()>=end:break
        time.sleep(.2)
    assert parent['background_enqueued']>=1,parent
    assert parent['background_started']<=parent['background_attempt_limit'] and parent['background_exact_started']<=parent['background_exact_attempt_limit'],parent
    summary['vector-warmup']={k:parent[k] for k in ('background_enqueued','background_started','background_completed','background_finished','background_preempted','background_drained','background_attempt_limit','background_exact_started','background_exact_completed','background_exact_finished','background_exact_attempt_limit','complete_blocks','coverage','density_ledger_writes','disk')}
    summary['vector-warmup'].update(wall_seconds=time.monotonic()-started,database_delta=delta(before,db_snapshot()),resource=resource_delta(resources_before,resource_snapshot()),exact_disk=obj(project+'/healthz')['postgis_query_cache']['exact_disk'])
elif a.phase in ('first','repeat','direct'):
    # First request is z22 immediately after the restart; descend afterward.
    levels=list(range(22,anchor,-1)) if a.phase=='first' else list(range(12,23))
    for z in levels:
        group(f'vector-z{z}',[task(f'vector-z{z}',z)],override=True,require_sql=a.phase=='direct')
    # Identical broad-region (z12) and local (z14) sibling coordinates.
    for t in tasks_quadrants():group(t[0],[t],override=True,require_sql=a.phase=='direct')
    if a.phase=='direct':group('direct-load-oracle',tasks_load(),override=True,require_sql=True)
elif a.phase in ('load','load-scene'):
    ts=tasks_load()
    # Fixed workload and reverse-order repetitions. Only active concurrency changes.
    for round_id,n in enumerate([1,2,4,8,16,16,8,4,2,1]):
        group(f'load-{round_id}-{n}',[(f'{t[0]}-{round_id}',*t[1:]) for t in ts],n,override=True)
# Correlate actual structured renderer events, not inferred stages. Missing
# stages on final cache hits remain absent instead of a forged zero duration.
by_id={r['request_id']:r for r in rows if r['request_id'] is not None};stage_values=collections.defaultdict(list);layer_counts=collections.Counter();errors=collections.Counter();background_attempts=[];log=subprocess.check_output(['docker','logs',a.renderer],stderr=subprocess.STDOUT,text=True,timeout=60)
for line in log.splitlines():
    try:e=json.loads(line)
    except ValueError:continue
    f=e.get('fields',{});rid=f.get('request_id');r=by_id.get(rid)
    if e.get('target')!='map_observability':continue
    if f.get('message') in ('parent_background_attempt','parent_background_exact_attempt'):
        background_attempts.append({k:f[k] for k in ('message','layer','parent_zoom','parent_x','parent_y','padding','child_zoom','child_x','child_y','outcome','duration_ms') if k in f})
    if r is None:continue
    if f.get('message')=='parent_membership_fallback':
        r.setdefault('membership_outcomes',[]).append(f.get('reason','unknown'))
    if f.get('stage')=='postgis_source' and f.get('layer'):
        r.setdefault('source_outcomes',[]).append([f['layer'],f.get('outcome','')])
    if f.get('message')=='request_complete':r['server_ms']=f['duration_ms'];assert f['status']==r['status']
    if f.get('message')=='composite_stages':r['composite_stages']={k:v for k,v in f.items() if k.endswith('_ms') or k in ['backend','painted','omitted','requested']}
    if f.get('stage') and isinstance(f.get('duration_ms'),(int,float)):
        stage_values[f['stage']].append(f['duration_ms']);r.setdefault('stage_sum_ms',{});r['stage_sum_ms'][f['stage']]=r['stage_sum_ms'].get(f['stage'],0)+f['duration_ms']
        if f.get('layer'):layer_counts[(f['stage'],f['layer'],f.get('outcome',''))]+=1
    if f.get('error_class'):errors[(f.get('operation',''),f['error_class'])]+=1
assert any('server_ms' in r for r in rows), 'actual request correlation required'
if any(r.get('cache')!='HIT' and r['status']==200 for r in rows):assert any(r.get('composite_stages') for r in rows if 'xyz' in r and r.get('cache')!='HIT' and r['status']==200)
# Fixed attribute pages from the actual public data path, no operator data.
attribute_witness={}
for layer in [l for l in layers if l.get('attributes_queryable') and l['kind']=='postgis'][:3]:
    page=obj(project+'/layers/'+layer['id']+'/attributes?offset=0&limit=10')
    assert page.get('scope')=='saved_layer_filter_all_scales' and isinstance(page.get('features'),list)
    attribute_witness[layer['id']]=hashlib.sha256(json.dumps(page,sort_keys=True,ensure_ascii=False,separators=(',',':')).encode()).hexdigest()
assert attribute_witness,'actual permitted native attribute layer required'

if a.phase in ('prime','first','repeat','load','load-scene'):
    summary['background_attempts']=background_attempts
    if a.phase=='prime':
        anchor=(summary['vector-warmup'].get('coverage') or {}).get('tile')
        summary['vector-warmup']['compact_attempts']=[r for r in background_attempts if [r.get('parent_zoom'),r.get('parent_x'),r.get('parent_y')]==anchor and r.get('padding') in (384,256)]
summary['stages']={'event_elapsed_ms':{k:quant(v) for k,v in sorted(stage_values.items())},'composite':{k:quant([r['composite_stages'][k] for r in rows if k in r.get('composite_stages',{})]) for k in ['source_wait_ms','geometry_ms','candidate_ms','rasterize_ms','isolated_ms','labels_symbols_ms','duration_ms']},'layer_outcomes':[list(k)+[v] for k,v in layer_counts.most_common()],'diagnostics':[list(k)+[v] for k,v in errors.most_common()]}
result={'phase':a.phase,'backend':backend,'software':health.get('software'),'hardware_confirmed':health.get('hardware_confirmed'),'attribution':health['attribution'],'health_before':{k:health[k] for k in ['postgis_query_cache','disk_tile_cache','observability']},'health_after':{k:v for k,v in obj(project+'/healthz').items() if k in ['postgis_query_cache','disk_tile_cache','observability']},'rows':rows,'summary':summary,'attribute_witness':attribute_witness}
(a.out/('phase-'+a.policy+'-'+a.phase+'.json')).write_text(json.dumps(result,indent=2));print('REAL_POSTGIS_PROFILE_OK',a.phase,'requests',len(rows))
