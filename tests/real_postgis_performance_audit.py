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
p=argparse.ArgumentParser();p.add_argument('base');p.add_argument('phase',choices=['production','production-restart','vector-prime','vector-children','vector-repeat','vector-direct','batch-off','batch-on','scene-off','scene-on','software-wgpu','compare']);p.add_argument('out',type=Path);p.add_argument('--db');p.add_argument('--renderer');a=p.parse_args();a.out.mkdir(parents=True,exist_ok=True)
project='/api/projects/ci-performance';lon,lat=37.62,54.19

def quant(v):
    if not v:return None
    xs=sorted(v);return dict(n=len(xs),p50_ms=statistics.median(xs),p95_ms=xs[max(0,math.ceil(.95*len(xs))-1)],max_ms=max(xs))
def summarize(rows,seconds):
    complete=[r for r in rows if r['status']==200 and not r['partial']]
    return dict(n=len(rows),full_200=len(complete),partial_200=sum(r['status']==200 and r['partial'] for r in rows),http_500=sum(r['status']==500 for r in rows),http_503=sum(r['status']==503 for r in rows),http_status=dict(collections.Counter(str(r['status']) for r in rows)),latency_all=quant([r['ms'] for r in rows]),latency_complete=quant([r['ms'] for r in complete]),complete_throughput_per_s=len(complete)/max(.001,seconds),offered_completed_per_s=len(rows)/max(.001,seconds),cache=dict(collections.Counter(r.get('cache') or 'none' for r in rows)))
if a.phase=='compare':
    files={f.stem:json.loads(f.read_text()) for f in a.out.glob('phase-*.json')}
    required={f'phase-{x}' for x in ('production','production-restart','vector-prime','vector-children','vector-repeat','vector-direct','batch-off','batch-on','scene-off','scene-on')}
    assert required<=set(files),('Missing required phases',sorted(required-set(files)))
    result=dict(source='full real public Tula OSM, DEM off. Same DB/import; app cache cold not OS/DB cold.',commit=os.environ.get('GITHUB_SHA'),phases={k:v['summary'] for k,v in files.items()},comparison={})
    for first,second,section,select in [('batch-off','batch-on','cold',lambda r:r['name'].startswith('cold-z')),('scene-off','scene-on','cold',lambda r:r['name'].startswith('scene-cold-z') and '-warm-' not in r['name']),('scene-off','scene-on','warm',lambda r:'-warm-' in r['name'])]:
        a1=files['phase-'+first];a2=files['phase-'+second]
        r1={r['name']:r for r in a1['rows'] if select(r)};r2={r['name']:r for r in a2['rows'] if select(r)}
        assert r1 and r1.keys()==r2.keys()
        full=[n for n in r1 if r1[n]['status']==r2[n]['status']==200 and not r1[n]['partial'] and not r2[n]['partial']];assert full
        mismatches=[n for n in full if r1[n]['sha256']!=r2[n]['sha256']]
        different_outcomes=[n for n in r1 if (r1[n]['status'],r1[n]['partial'])!=(r2[n]['status'],r2[n]['partial'])]
        assert a1['attribute_witness']==a2['attribute_witness'],('actual attribute page changed',first,second)
        result['comparison'][first+'→'+second+'-'+section]={'raw_cache_hits':[v['health_after']['postgis_query_cache']['hits']-v['health_before']['postgis_query_cache']['hits'] for v in (a1,a2)],'processed_scene_hits':[v['health_after']['postgis_query_cache']['scenes']['hits']-v['health_before']['postgis_query_cache']['scenes']['hits'] for v in (a1,a2)],'common_full':len(full),'exact_png_mismatches':mismatches,'different_outcomes':different_outcomes,'paired_p50_ms':[statistics.median([r[n]['ms'] for n in full]) for r in (r1,r2)]}
        # Do not silently hide incomplete pairs or claim acceleration with pixel changes.
        assert not mismatches,(first,second,section,mismatches)
    # Separate direct SQL oracle for every requested level. Prime only z14,
    # then z22 FIRST after restart, then descend. Later child requests may
    # benefit from coverage earlier siblings established; report each phase.
    vector_rows={k:{tuple(r['xyz']):r for r in files['phase-'+k]['rows'] if r['name'].startswith('vector-z')} for k in ('vector-prime','vector-children','vector-repeat','vector-direct')}
    for k,levels in [('vector-prime',[14]),('vector-children',list(range(22,14,-1))),('vector-repeat',list(range(14,23))),('vector-direct',list(range(14,23)))]:
        assert [r['xyz'][0] for r in files['phase-'+k]['rows'] if r['name'].startswith('vector-z')]==levels,('unexpected vector request order',k)
    first={**vector_rows['vector-prime'],**vector_rows['vector-children']};repeat=vector_rows['vector-repeat'];direct=vector_rows['vector-direct']
    assert len(first)==9 and first.keys()==repeat.keys()==direct.keys()
    assert all(r.get('cache')!='HIT' for rr in (first,repeat,direct) for r in rr.values())
    comparisons=[]
    for xyz in sorted(first):
        z=xyz[0];rr=[first[xyz],repeat[xyz],direct[xyz]];complete=[r['status']==200 and not r['partial'] for r in rr]
        assert len({r['sha256'] for r,ok in zip(rr,complete) if ok})<=1,('vector/direct PNG mismatch',xyz,rr)
        groups=[files['phase-'+k]['summary'][f'vector-z{z}'] for k in ('vector-prime' if z==14 else 'vector-children','vector-repeat','vector-direct')]
        comparisons.append({'xyz':xyz,'full':complete,'statuses':[r['status'] for r in rr],'ms':[r['ms'] for r in rr],'sql_calls':[g['database_delta'].get('spatial_render',{}).get('calls',0) for g in groups],'cache_counters':[g['source_cache_delta'] for g in groups],'source_outcomes':[r.get('source_outcomes',[]) for r in rr]})
    assert any(all(row['full']) for row in comparisons),'no complete vector/direct match'
    assert len({json.dumps(files['phase-'+k]['attribute_witness'],sort_keys=True) for k in vector_rows})==1,'attribute witness differs across vector/direct phases'
    warmup=files['phase-vector-prime']['summary']['vector-warmup']
    assert warmup['background_enqueued']>=1 and warmup['background_finished']>=1,warmup
    # Compare every sampled sibling separately. Exact pixel comparison is
    # required even for a request that honestly needed a SQL fallback.
    siblings={k:{r['name']:r for r in files['phase-'+k]['rows'] if r['name'].startswith('quadrant-')} for k in ('vector-children','vector-repeat','vector-direct')}
    assert len(siblings['vector-children'])==12 and siblings['vector-children'].keys()==siblings['vector-repeat'].keys()==siblings['vector-direct'].keys()
    quad=[]
    for name,r in siblings['vector-children'].items():
        repeat=siblings['vector-repeat'][name];q=siblings['vector-direct'][name];rr=(r,repeat,q);assert r['xyz']==repeat['xyz']==q['xyz']
        full=[x['status']==200 and not x['partial'] for x in rr]
        if all(full):assert len({x['sha256'] for x in rr})==1,('sibling/direct PNG mismatch',name,rr)
        assert all(x.get('cache')!='HIT' for x in rr)
        groups=[files['phase-'+k]['summary'][name] for k in ('vector-children','vector-repeat','vector-direct')]
        quad.append({'name':name,'xyz':r['xyz'],'full':full,'ms':[x['ms'] for x in rr],'sql_calls':[g['database_delta'].get('spatial_render',{}).get('calls',0) for g in groups],'cache_counters':[g['source_cache_delta'] for g in groups],'source_outcomes':[x.get('source_outcomes',[]) for x in rr],'membership_outcomes':[x.get('membership_outcomes',[]) for x in rr]})
    result['vector_disk']={'label':'z14 background idle anchor, z22 first after restart; then z21..15 and four sibling centers at z15/18/22; second restart center and all sibling repeats; direct no-cache independent SQL oracle; no final PNG hits. Report fallback and background separately.','warmup':warmup,'levels':comparisons,'quadrants':quad}
    prod={tuple(r['xyz']):r for r in files['phase-production']['rows'] if 'xyz' in r and r['status']==200 and not r['partial']}
    repeated=[r for r in files['phase-production-restart']['rows'] if r['status']==200 and not r['partial'] and tuple(r['xyz']) in prod]
    assert repeated and all(r['sha256']==prod[tuple(r['xyz'])]['sha256'] for r in repeated)
    result['restart']={'matching_full':len(repeated),'cache_hits':sum(r['cache']=='HIT' for r in repeated)}
    (a.out/'performance-summary.json').write_text(json.dumps(result,indent=2));print('REAL_RENDER_AUDIT_OK',json.dumps({'phases':list(files),'comparisons':result['comparison'],'vector_disk':result['vector_disk'],'restart':result.get('restart')},ensure_ascii=True));raise SystemExit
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
backend=health['backend'];renderer='gpu' if a.phase=='software-wgpu' else 'cpu'
assert (backend=='cpu')==(renderer=='cpu'),(backend,renderer)
if a.phase=='software-wgpu':assert health.get('software') is True and not health.get('hardware_confirmed'),health
# Prove the intended policy was actually accepted by the running renderer.
q=health['postgis_query_cache']
if a.phase in ['batch-off','batch-on','vector-direct']:
    assert q['mode']=='off' and not q['parent']['enabled'] and not q['exact_disk']['enabled'] and not q['scenes']['enabled'],q
    if a.phase.startswith('batch-'):assert q['auto_batch']==(a.phase=='batch-on'),q
elif a.phase in ['scene-off','scene-on']:
    assert q['mode']=='read-write' and q['ttl_seconds']==30 and not q['parent']['enabled'] and not q['exact_disk']['enabled'] and q['scenes']['enabled']==(a.phase=='scene-on'),q
elif a.phase in ['vector-prime','vector-children','vector-repeat']:
    assert q['mode']=='read-write' and q['parent']['enabled'] and q['parent']['parent_zoom']==14 and q['parent']['max_zoom']==22 and q['parent']['interactive_policy']=='background' and q['exact_disk']['enabled'] and not q['scenes']['enabled'],q
    assert q['parent']['disk']['available'] and q['exact_disk']['disk']['available'],q
    assert [(b['min_zoom'],b['max_zoom']) for b in q['parent']['bands']]==[(14,17),(18,22)],q
if a.phase.startswith(('batch-','scene-','vector-')):assert not health['disk_tile_cache']['enabled'] and not health['raster_source_cache']['enabled'],health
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
    return {'raw_ram_hits':q['hits'],'queries_started':q['queries_started'],'batch_queries_started':q['batch_queries_started'],'parent_hits':parent['hits'],'parent_ram_hits':parent['ram_hits'],'parent_disk_hits':pd.get('hits',0),'parent_complete_blocks':parent['complete_blocks'],'parent_loads_started':parent['loads_started'],'parent_fallbacks':parent['fallbacks'],'exact_disk_hits':exact['hits'],'exact_disk_reads':ed.get('hits',0),'exact_disk_writes':exact['writes'],'background_exact_started':parent['background_exact_started'],'background_exact_completed':parent['background_exact_completed'],'background_exact_finished':parent['background_exact_finished'],'scene_hits':scene['hits']}
rows=[];summary={}
def group(name,tasks,concurrency=1,override=False,paired=None,require_sql=False):
    cache_before=cache_counters(obj(project+'/healthz')) if override else None
    before=db_snapshot();start=time.perf_counter()
    if concurrency==1: rr=[render(t,override) for t in tasks]
    else:
        with concurrent.futures.ThreadPoolExecutor(concurrency) as pool:rr=list(pool.map(lambda t:render(t,override),tasks))
    elapsed=time.perf_counter()-start;after=db_snapshot()
    stats=summarize(rr,elapsed);stats['database_delta']=delta(before,after);stats['wall_seconds']=elapsed;summary[name]=stats;rows.extend(rr)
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

if a.phase=='production':
    # Standard cold application tiles and immediate same-key return. At low
    # zoom adjacent tiles can be outside the source; center is measured separately.
    for z in [4,8,12,14,16,18,20]:
        ts=[task(f'z{z}-cold-{i}',z,dx,dy) for i,(dx,dy) in enumerate([(0,0),(-1,0),(1,0),(0,-1),(0,1)])]
        # Center first, explicit warm same-key request immediately per tile
        # rather than after a long batch that could cross external source TTL.
        c=[];w=[];start=time.perf_counter();before=db_snapshot()
        for t in ts:
            r=render(t);q=render(('warm-'+t[0],*t[1:]));c.append(r);w.append(q)
            if r['status']==q['status']==200 and not r['partial'] and not q['partial']:assert r['sha256']==q['sha256']
        elapsed=time.perf_counter()-start;summary[f'z{z}-cold']=summarize(c,sum(x['ms'] for x in c)/1000);summary[f'z{z}-warm']=summarize(w,sum(x['ms'] for x in w)/1000);summary[f'z{z}-pair-db']=dict(database_delta=delta(before,db_snapshot()),wall_seconds=elapsed);rows.extend(c+w)
    group('zoom-return',[task(f'zoom-{i}',z) for i,z in enumerate([12,14,16,18,20,18,16,14,12])]);
    for n,z in [(1,15),(2,17),(4,19),(8,18)]:
        # Mixed interactive zoom workload, not an equal-work scaling benchmark.
        # Source can reuse proven region data from preceding zooms; report it.
        offsets=[(-2,-2),(-2,1),(-1,2),(1,2),(2,1),(2,-2),(0,-2),(2,0)]
        tasks=[task(f'concurrency-{n}-{i}',z,dx,dy) for i,(dx,dy) in enumerate(offsets)]
        group(f'concurrency-{n}',tasks,n)
    unique=task('same-key',19,3,3);q=[(f'same-key-{i}',*unique[1:]) for i in range(8)]
    rr=group('same-key-coalescing',q,8);digests={r['sha256'] for r in rr if r['status']==200 and not r['partial']};assert len(digests)<=1
    # User-visible WMS same native z16 tile-aligned 2×2 square, bounded by 128 operations.
    z=16;x,y=tile(z);half=20037508.342789244;span=2*half/(2**z);bbox=[-half+x*span,half-(y+2)*span,-half+(x+2)*span,half-y*span]
    ids=[l['id'] for l in visible(z)];assert len(ids)*4<=128
    path=project+'/wms?'+urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,bbox)),WIDTH=512,HEIGHT=512,LAYERS=','.join(ids),STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=4,PRIORITIES=','.join(map(str,range(len(ids)))),renderer='cpu'))
    pre=db_snapshot();wr=[]
    for i in range(2):
        code,h,raw,ms=fetch(path);wr.append(dict(name=f'wms-{i}',status=code,partial=h.get('x-map-partial')=='true',cache=h.get('x-map-cache'),ms=ms,request_id=int(h['x-map-request-id']) if 'x-map-request-id'in h else None,sha256=hashlib.sha256(raw).hexdigest() if code==200 else None,bytes=len(raw)))
    if all(r['status']==200 and not r['partial'] for r in wr):assert wr[0]['sha256']==wr[1]['sha256']
    summary['wms']=dict(summarize(wr,sum(r['ms'] for r in wr)/1000),database_delta=delta(pre,db_snapshot()));rows.extend(wr)
elif a.phase=='production-restart':
    group('restart-durable-cached',[task(f'restart-z{z}',z) for z in [4,8,12,14,16,18,20]])
elif a.phase.startswith('vector-'):
    # z22 is the first detailed request after z14 prime and a server restart.
    # Every request bypasses final PNG, but a saved identical paint retains
    # canonical feature/source/filter identity for real vector cache lookups.
    levels=[14] if a.phase=='vector-prime' else list(range(22,14,-1)) if a.phase=='vector-children' else list(range(14,23))
    for z in levels:
        group(f'vector-z{z}',[task(f'vector-z{z}',z)],override=True,require_sql=a.phase in ['vector-prime','vector-direct'])
    if a.phase=='vector-prime':
        # Wait the worker's bounded lifetime; draining is an idle progress
        # indicator, never a claim that every possible region is complete.
        before=db_snapshot();started=time.monotonic();end=started+49
        while True:
            p=obj(project+'/healthz')['postgis_query_cache']['parent']
            if p['background_drained']>0 or time.monotonic()>=end:break
            time.sleep(.2)
        assert p['background_enqueued']>=1 and p['background_finished']>=1,p
        assert p['background_started']<=p['background_attempt_limit'] and p['background_exact_started']<=p['background_exact_attempt_limit'],p
        summary['vector-warmup']={k:p[k] for k in ('background_enqueued','background_started','background_completed','background_finished','background_preempted','background_drained','background_attempt_limit','background_exact_started','background_exact_completed','background_exact_finished','background_exact_attempt_limit','complete_blocks','coverage','density_ledger_writes','disk')}
        summary['vector-warmup'].update(wall_seconds=time.monotonic()-started,database_delta=delta(before,db_snapshot()),exact_disk=obj(project+'/healthz')['postgis_query_cache']['exact_disk'])
    elif a.phase in ['vector-children','vector-repeat','vector-direct']:
        x,y=tile(14)
        for z in (15,18,22):
            stride=1<<(z-15)
            for i,(dx,dy) in enumerate(((0,0),(1,0),(0,1),(1,1))):
                name=f'quadrant-{z}-{i}';t=(name,z,(x<<(z-14))+dx*stride+(stride//2),(y<<(z-14))+dy*stride+(stride//2))
                group(name,[t],override=True,require_sql=a.phase=='vector-direct')
elif a.phase in ['batch-off','batch-on']:
    # Cold exact spatial requests with all source/final caches off; compare
    # SQL roundtrips and pixels of identical inputs on the same renderer image.
    group('paired-cold',[task(f'cold-z{z}-{i}',z,dx,dy) for z in [8,12,14,16,18] for i,(dx,dy) in enumerate([(0,0),(-1,0),(0,1)])],override=True,require_sql=True)
    if a.phase=='batch-on':
        # Equal fixed eight XYZ queries for all worker counts, app source and
        # final caches disabled. Reverse-order repetition limits DB-warm bias.
        offsets=[(-2,-2),(-2,1),(-1,2),(1,2),(2,1),(2,-2),(0,-2),(2,0)]
        baseline=None
        for round_id,n in enumerate([1,2,4,8,8,4,2,1]):
            ts=[task(f'equal-concurrency-{round_id}-{n}-{i}',16,dx,dy) for i,(dx,dy) in enumerate(offsets)]
            rr=group(f'equal-concurrency-{round_id}-{n}',ts,n,override=True,paired=baseline,require_sql=True)
            if baseline is None:baseline=rr
elif a.phase in ['scene-off','scene-on']:
    for z in [14,16,18]:
        tasks=[task(f'scene-cold-z{z}-{i}',z,dx,dy) for i,(dx,dy) in enumerate([(0,0),(-1,0),(0,1)])]
        for t in tasks:
            q=group(t[0],[t],override=True)
            repeated=[(f'{t[0]}-warm-{i}',*t[1:]) for i in range(3)]
            group(t[0]+'-warm',repeated,override=True,paired=q*3)
else:group('software-wgpu-cold',[task(f'gpu-z{z}-{i}',z,dx,dy) for z in [14,16,18] for i,(dx,dy) in enumerate([(0,0),(-1,0),(0,1)])])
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

if a.phase.startswith('vector-'):
    summary['background_attempts']=background_attempts
    if a.phase=='vector-prime':
        anchor=summary['vector-warmup']['coverage']['tile']
        summary['vector-warmup']['compact_attempts']=[r for r in background_attempts if [r.get('parent_zoom'),r.get('parent_x'),r.get('parent_y')]==anchor and r.get('padding') in (384,256)]
summary['stages']={'event_elapsed_ms':{k:quant(v) for k,v in sorted(stage_values.items())},'composite':{k:quant([r['composite_stages'][k] for r in rows if k in r.get('composite_stages',{})]) for k in ['source_wait_ms','geometry_ms','candidate_ms','rasterize_ms','isolated_ms','labels_symbols_ms','duration_ms']},'layer_outcomes':[list(k)+[v] for k,v in layer_counts.most_common()],'diagnostics':[list(k)+[v] for k,v in errors.most_common()]}
result={'phase':a.phase,'backend':backend,'software':health.get('software'),'hardware_confirmed':health.get('hardware_confirmed'),'attribution':health['attribution'],'health_before':{k:health[k] for k in ['postgis_query_cache','disk_tile_cache','observability']},'health_after':{k:v for k,v in obj(project+'/healthz').items() if k in ['postgis_query_cache','disk_tile_cache','observability']},'rows':rows,'summary':summary,'attribute_witness':attribute_witness}
(a.out/('phase-'+a.phase+'.json')).write_text(json.dumps(result,indent=2));print('REAL_POSTGIS_PROFILE_OK',a.phase,'requests',len(rows))
