"""Actual managed public Tula equivalent soviet-civil style. No operator data.
Cold strict sibling SQL proof; independent direct PNG oracle. Physical GPU not available.
"""
import argparse,collections,concurrent.futures,hashlib,json,math,subprocess,time
from pathlib import Path
from urllib.request import Request,urlopen
from urllib.error import HTTPError,URLError
p=argparse.ArgumentParser();p.add_argument('base');p.add_argument('phase',choices=['transition','cold','restart','direct','compare']);p.add_argument('out',type=Path);p.add_argument('--db');p.add_argument('--renderer');a=p.parse_args();a.out.mkdir(parents=True,exist_ok=True)
project='/api/projects/ci-performance';lon,lat=37.62,54.19
if a.phase=='compare':
    phases={x:json.loads((a.out/(x+'.json')).read_text()) for x in ('transition','cold','restart','direct')}
    d={r['name']:r for r in phases['direct']['rows']}
    matched=[];failed=[]
    for phase in ('cold','restart'):
        assert phases[phase]['sql'].get('child',0)==0,phases[phase]['sql']
        for r in phases[phase]['rows']:
            if r['status']==200:
                oracle=d[r['name'].removeprefix('warm-') if r['name'].startswith('warm-sibling-') else r['name']];assert oracle['status']==200 and not r['partial'] and not oracle['partial'] and r['sha256']==oracle['sha256'],(phase,r,oracle)
                matched.append((phase,r['name']))
            else:failed.append((phase,r['name'],r['status'],r.get('code'),r.get('layer')))
    sparse=[r for r in phases['cold']['rows'] if r['name'].startswith('sibling-')]
    assert len(sparse)==32 and all(r['status']==200 for r in sparse),('cold sparse coverage not proven',[(r['name'],r['status'],r.get('code')) for r in sparse])
    assert phases['cold']['sparse_sql'].get('parent')==1 and phases['cold']['sparse_sql'].get('child',0)==0,phases['cold']['sparse_sql']
    warm=[r for r in phases['restart']['rows'] if r['name'].startswith('warm-') and not r['name'].startswith('warm-sibling-')]
    assert len(warm)==3 and all(r['status']==200 for r in warm),warm
    assert phases['restart']['sql'].get('parent',0)==0,phases['restart']['sql']
    assert phases['restart']['warm_sql'].get('parent',0)==0 and phases['restart']['warm_sql'].get('child',0)==0,phases['restart']['warm_sql']
    parallel=[r for r in phases['restart']['rows'] if r['name'].startswith('warm-sibling-')]
    assert len(parallel)==32 and all(r['status']==200 for r in parallel),parallel
    assert phases['restart']['parallel_sql'].get('child',0)==0 and phases['restart']['parallel_sql'].get('parent',0)==0,phases['restart']['parallel_sql']
    assert phases['restart']['fresh_reject']['code']=='strict_parent_ineligible',phases['restart']['fresh_reject']
    assert phases['transition']['high_sql'].get('child',0)==0,phases['transition']['high_sql']
    for r in phases['transition']['rows']:
        z=r['xyz'][0]
        if z<15:continue
        if r['status']==200:
            oracle=d[f'full-cold-{z}'];assert oracle['status']==200 and not r['partial'] and not oracle['partial'] and r['sha256']==oracle['sha256'],('transition',r,oracle)
            matched.append(('transition',r['name']))
        else:failed.append(('transition',r['name'],r['status'],r.get('code'),r.get('layer')))
    traces={p:json.loads((a.out/(p+'-trace.json')).read_text()) for p in ('cold','restart')}
    published=[e for e in traces['cold']['events'] if e.get('message')=='strict_parent_paged_published']
    selected=[e for e in traces['restart']['events'] if e.get('message')=='strict_parent_paged_selected']
    assert published and selected,('paged path not exercised',published,selected[:1])
    parallel_ms=sorted(r['ms'] for r in parallel)
    summary={'regional_auto':phases['cold']['health_before']['regional_auto'],'parallel16_warm_ms':{'p50':(parallel_ms[15]+parallel_ms[16])/2,'p95':parallel_ms[30],'max':parallel_ms[-1]},'parallel16_warm_sql':phases['restart']['parallel_sql'],'published_parent_pages':published,'restart_paged_selection':selected,'matched_exact_png':len(matched),'explicit_failures':failed,'cold_sparse_sql':phases['cold']['sparse_sql'],'restart_warm_sql':phases['restart']['warm_sql'],'strict_cold_stats':phases['cold']['health_after'],'strict_restart_stats':phases['restart']['health_after']}
    (a.out/'strict-summary.json').write_text(json.dumps(summary,indent=2));print('STRICT_PARENT_ACTUAL_RESULT',json.dumps(summary)[:10000]);assert not failed,('strict full style not complete',failed);print('STRICT_PARENT_ACTUAL_PASS');raise SystemExit
assert a.db and a.renderer
def fetch(path,body=None,timeout=100):
    req=Request(a.base+path,data=None if body is None else json.dumps(body).encode(),method='GET' if body is None else 'POST',headers={'Content-Type':'application/json'})
    start=time.perf_counter()
    try:
        try:r=urlopen(req,timeout=timeout)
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
h=obj(project+'/healthz');q=h['postgis_query_cache'];layers=obj(project+'/layers')
assert h['backend']=='cpu'
if a.phase=='direct':assert not q['parent']['enabled'] and not q['exact_disk']['enabled']
else:
    assert q['parent']['interactive_policy']=='strict' and q['parent']['strict_anchor']==14 and q['parent']['strict_min_zoom']==15,q['parent']
    assert q['parent']['disk']['available'] and q['parent']['disk']['unlimited']
    assert q['parent']['regional_auto']=='strict_managed' and q['parent']['strict_managed_only'] is True,q['parent']
# Select one real visible sparse source, retaining exact original layer style.
# Prefer railways, then admin. Distinguish sparse proof from full preset outcome.
sparse=next((l for name in ('railways','admin-boundaries','coastline') for l in active(22) if l['id']==name and l['kind']=='postgis'),None)
assert sparse is not None,[(l['id'],l['kind'])for l in active(22)]
def render(name,z,x,y,selected,fresh=False,timeout=100):
    if not selected:return {'name':name,'xyz':[z,x,y],'status':0,'code':'empty_selection'}
    body={'layers':[{'id':l['id']} for l in selected],'renderer':'cpu','recover_sources':True}
    # Exact same saved style override bypasses derived PNG without modifying
    # geometry or style. Actual strict parent path must still be used.
    ix=next(i for i,l in enumerate(selected)if l['kind']=='postgis' and l.get('style'))
    body['layers'][ix]['style']=selected[ix]['style']
    if fresh:body['fresh']=True
    code,heads,raw,ms=fetch(project+f'/composite/{z}/{x}/{y}.png',body,timeout)
    if code==200:assert raw.startswith(b'\x89PNG\r\n\x1a\n')
    try:err=json.loads(raw) if code not in (0,200) else {}
    except ValueError:err={}
    error=err.get('error',{}) if isinstance(err.get('error'),dict) else err
    return {'name':name,'xyz':[z,x,y],'status':code,'partial':heads.get('x-map-partial','').lower()=='true','sha256':hashlib.sha256(raw).hexdigest()if code==200 else None,'ms':ms,'code':error.get('code'),'layer':error.get('layer')or error.get('layer_id'),'stage':error.get('stage'),'layers':len(selected)}
def center(name,z,sel,fresh=False):return render(name,z,*tile(z),sel,fresh)
def siblings():
    z=19;x,y=tile(z);ax,ay=tile(14);side=1<<(z-14)
    lx=max(ax*side,min(x-3,(ax+1)*side-8));ly=max(ay*side,min(y-1,(ay+1)*side-4))
    return [(f'sibling-{i}',z,lx+i%8,ly+i//8,[sparse])for i in range(32)]
def idle():
    for _ in range(60):
        h=obj(project+'/healthz')['postgis_query_cache']['parent']
        if h.get('strict_build_pending',0)==0:return
        time.sleep(.25)
    raise RuntimeError('strict build queue failed to drain')
rows=[];b=db();result={'phase':a.phase,'sparse':sparse['id'],'active_full_z18':len(active(18)),'health_before':q['parent']}
if a.phase=='transition':
    for z in (10,14):rows.append(center(f'transition-{z}',z,active(z)))
    idle();high=db()
    for z in (15,16,17,18,20,22):rows.append(center(f'transition-{z}',z,active(z)))
    idle();result['high_sql']=delta(high,db())
elif a.phase=='cold':
    # One short-lived requester followed by 32 same-parent siblings.
    # Detached build must not lose its single-flight while callers join.
    tasks=siblings();rows=[]
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        abandoned=pool.submit(render,'cancelled-probe',*tasks[0][1:],False,.03)
        rows=list(pool.map(lambda t:render(*t),tasks))
        result['cancelled_probe']=abandoned.result()
    idle();result['sparse_sql']=delta(b,db())
    # Full actual preset may hit strict density/membership limits. Such
    # failures must be explicit, not partial or per-child SQL fallback.
    for z in (15,16,17,18,20,22):rows.append(center(f'full-cold-{z}',z,active(z)))
elif a.phase=='restart':
    for z in (22,20,18):rows.append(center(f'warm-{z}',z,[sparse]))
    idle();result['warm_sql']=delta(b,db())
    start=db();tasks=[('warm-'+t[0],*t[1:]) for t in siblings()]
    with concurrent.futures.ThreadPoolExecutor(16) as pool:
        rows.extend(pool.map(lambda t:render(*t),tasks))
    idle();result['parallel_sql']=delta(start,db())
    for z in (15,16,17,18,20,22):rows.append(center(f'full-restart-{z}',z,active(z)))
    result['fresh_reject']=center('fresh-high-reject',19,[sparse],True)
else:
    for t in siblings():rows.append(render(*t))
    for z in (22,20,18):rows.append(center(f'warm-{z}',z,[sparse]))
    for z in (15,16,17,18,20,22):
        for tag in ('cold','restart'):rows.append(center(f'full-{tag}-{z}',z,active(z)))
idle();result['sql']=delta(b,db());result['rows']=rows;result['health_after']=obj(project+'/healthz')['postgis_query_cache']['parent']
(a.out/(a.phase+'.json')).write_text(json.dumps(result,indent=2))
print('STRICT_PHASE',a.phase,'SQL',result['sql'],'statuses',dict(collections.Counter(r['status'] for r in rows)))
