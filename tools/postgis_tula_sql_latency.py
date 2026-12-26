"""Dedicated disposable CI Tula benchmark; no production DB configuration.

Measure native PostgreSQL planning/execution statistics separately from the
renderer-observed spatial query round trip and full uncached PNG render.
Do not reset or modify PostgreSQL statements/data in this program.
"""
import argparse,hashlib,json,math,statistics,subprocess,time,urllib.request
from pathlib import Path

p=argparse.ArgumentParser()
p.add_argument('base');p.add_argument('mode',choices=('off','on','compare'));p.add_argument('out',type=Path)
p.add_argument('--phase',type=int,choices=(1,2,3,4));p.add_argument('--db');p.add_argument('--renderer')
a=p.parse_args();a.out.mkdir(parents=True,exist_ok=True)
project='/api/projects/ci-soviet-civil'
def med(values):return statistics.median(values)
def sha(raw):return hashlib.sha256(raw).hexdigest()
def compare():
    phases=[json.loads((a.out/f'phase-{i}.json').read_text()) for i in range(1,5)]
    assert [r['mode'] for r in phases]==['off','on','on','off']
    assert all(r['layers']==phases[0]['layers'] and r['tile']==phases[0]['tile'] for r in phases)
    raw=(a.out/'phase-1.png').read_bytes()
    for i,r in enumerate(phases,1):
        image=(a.out/f'phase-{i}.png').read_bytes()
        assert image==raw and sha(image)==r['sha256']
    keys=phases[0]['rounds'][0].keys()
    def summarize(mode):
        rounds=[x for r in phases if r['mode']==mode for x in r['rounds']]
        assert len(rounds)==6
        return {'mode':mode,'rounds':rounds,'medians':{key:med([x[key] for x in rounds]) for key in keys if key!='request_id'}}
    off,on=summarize('off'),summarize('on');b,c=off['medians'],on['medians']
    assert c['spatial_calls']<b['spatial_calls'] and c['batch_queries_completed']>0
    assert b['batch_fallbacks']==c['batch_fallbacks']==0
    ratios={k:b[k]/c[k] for k in ('renderer_full_png_ms','db_spatial_plan_exec_ms','db_spatial_exec_ms','renderer_spatial_roundtrip_sum_ms','db_reader_plan_exec_ms') if c[k]>0}
    report={'geography':phases[0]['geography'],'tile':phases[0]['tile'],'layers':phases[0]['layers'],
        'sha256':sha(raw),'attribution':phases[0]['attribution'],'mode_order':['off','on','on','off'],
        'database_buffers':'warm; one discarded render per fresh renderer process, same database throughout',
        'renderer_caches':'source, parent, final PNG and raster cache disabled',
        'timing_note':'DB native times are accumulated pg_stat_statements durations, not parallel wall-clock latency. Renderer spatial round trips include SQL/network; active wall interval is approximate from millisecond log timestamps.',
        'before':off,'after':on,'ratios_before_over_after':ratios}
    (a.out/'sql-latency-comparison.json').write_text(json.dumps(report,indent=2))
    print('NATIVE SQL LATENCY MEDIAN (six measured renders per mode, exact PNG):')
    for k in ('spatial_calls','spatial_plans','db_spatial_plan_ms','db_spatial_exec_ms','db_spatial_plan_exec_ms',
              'db_spatial_mean_exec_ms','db_reader_calls','db_reader_plan_exec_ms','renderer_spatial_roundtrip_sum_ms',
              'renderer_spatial_mean_roundtrip_ms','renderer_spatial_active_wall_ms','renderer_metadata_sum_ms',
              'renderer_full_png_ms','full_client_png_ms'):
        print(f'{k}: {b[k]:.3f} -> {c[k]:.3f}')
    print('identical PNG sha256:',report['sha256'],'source and PNG cache disabled; warm DB, not user 895MB data')
if a.mode=='compare':
    compare();raise SystemExit(0)

assert a.phase is not None and a.db and a.renderer
assert [None,'off','on','on','off'][a.phase]==a.mode

def request(path,body=None):
    req=urllib.request.Request(a.base+path,data=None if body is None else json.dumps(body).encode(),
        method='GET' if body is None else 'POST',headers={'Content-Type':'application/json'})
    with urllib.request.urlopen(req,timeout=180) as r:
        return r.headers,r.read()
def js(path):return json.loads(request(path)[1])
def stats():return js(project+'/healthz')['postgis_query_cache']

# Only the disposable regional fixture reader's current database. Spatial
# statements use the fixed native renderer CTE, not raw user-supplied SQL.
# Nested statement/utility calls are reported separately from native spatial
# SELECT count; no query text, credentials, feature attributes are exported.
SQL="""
WITH reader AS (
 SELECT *, query LIKE '%WITH search AS MATERIALIZED%' AND query LIKE '%planet_osm_%' AS spatial
 FROM pg_stat_statements
 WHERE dbid=(SELECT oid FROM pg_database WHERE datname=current_database())
 AND userid=(SELECT oid FROM pg_roles WHERE rolname='region_reader')
)
SELECT json_build_object(
 'spatial_calls',COALESCE(sum(calls) FILTER(WHERE spatial),0),
 'spatial_plans',COALESCE(sum(plans) FILTER(WHERE spatial),0),
 'db_spatial_plan_ms',COALESCE(sum(total_plan_time) FILTER(WHERE spatial),0),
 'db_spatial_exec_ms',COALESCE(sum(total_exec_time) FILTER(WHERE spatial),0),
 'db_reader_calls',COALESCE(sum(calls),0),
 'db_reader_plan_ms',COALESCE(sum(total_plan_time),0),
 'db_reader_exec_ms',COALESCE(sum(total_exec_time),0)
) FROM reader
"""
def pg_stats():
    return json.loads(subprocess.check_output(['docker','exec',a.db,'psql','-XAt','-v','ON_ERROR_STOP=1',
        '-U','postgres','-d','regional','-c',SQL],text=True))
def pg_delta(before,after):
    d={k:after[k]-before[k] for k in before}
    assert d['spatial_calls']>0 and all(v>=-1e-8 for v in d.values()),(before,after)
    d['db_spatial_plan_exec_ms']=d['db_spatial_plan_ms']+d['db_spatial_exec_ms']
    d['db_reader_plan_exec_ms']=d['db_reader_plan_ms']+d['db_reader_exec_ms']
    d['db_spatial_mean_exec_ms']=d['db_spatial_exec_ms']/d['spatial_calls']
    d['db_spatial_mean_plan_exec_ms']=d['db_spatial_plan_exec_ms']/d['spatial_calls']
    return d

def interval_union(intervals):
    total=0.;start=end=None
    for l,r in sorted(intervals):
        if end is None:start,end=l,r
        elif l>end:total+=end-start;start,end=l,r
        else:end=max(end,r)
    return total+(end-start if end is not None else 0.)

def renderer_timing(request_id,spatial_calls):
    # These are existing redacted DEBUG telemetry stages (no production logging
    # changes). Each request ID belongs to one freshly started renderer process.
    logs=subprocess.check_output(['docker','logs',a.renderer],stderr=subprocess.STDOUT,text=True)
    by={}
    full=None
    for line in logs.splitlines():
        try:obj=json.loads(line)
        except (ValueError,TypeError):continue
        if obj.get('target')!='map_observability':continue
        f=obj.get('fields',{})
        if f.get('request_id')!=request_id:continue
        if f.get('message')=='request_complete' and f.get('operation')=='composite_preview':
            assert f.get('status')==200 and f.get('outcome')=='ok'
            full=f['duration_ms']
        if f.get('message')!='stage' or f.get('outcome') not in ('ok','reused'):continue
        stage=f.get('stage');ms=f.get('duration_ms');ts=obj.get('timestamp_unix_ms')
        if stage in ('postgis_query','postgis_metadata','postgis_connect','postgis_decode') and isinstance(ms,(int,float)):
            by.setdefault(stage,[]).append((ms,ts-ms,ts))
    query=by.get('postgis_query',[])
    assert full is not None and len(query)==spatial_calls and len(by.get('postgis_metadata',[]))==spatial_calls,(request_id,spatial_calls,{k:len(v) for k,v in by.items()})
    rt=[x[0] for x in query]
    return {'renderer_full_png_ms':full,'renderer_spatial_roundtrip_sum_ms':sum(rt),
        'renderer_spatial_mean_roundtrip_ms':statistics.mean(rt),'renderer_spatial_max_roundtrip_ms':max(rt),
        'renderer_spatial_active_wall_ms':interval_union([(x[1],x[2]) for x in query]),
        'renderer_metadata_sum_ms':sum(x[0] for x in by.get('postgis_metadata',[])),
        'renderer_connect_sum_ms':sum(x[0] for x in by.get('postgis_connect',[])),
        'renderer_decode_sum_ms':sum(x[0] for x in by.get('postgis_decode',[]))}

health=js(project+'/healthz')
assert 'OpenStreetMap' in health['attribution']
assert stats()['mode']=='off' and stats()['auto_batch']==(a.mode=='on')
assert not stats()['parent']['enabled'] and not health['disk_tile_cache']['enabled'] and not health['raster_source_cache']['enabled']
layers=js(project+'/layers')
z=17;n=2**z;lon,lat=37.62,54.19
x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
visible=[l for l in layers if l['visible'] and l['opacity']>0 and l['min_zoom']<=z<=l['max_zoom']]
assert sum(l['kind']=='postgis' for l in visible)>=8
body={'layers':[{'id':l['id'],'opacity':l['opacity']} for l in visible],
      'priorities':list(range(len(visible))),'renderer':'cpu'}
path=project+f'/composite/{z}/{x}/{y}.png'
# Warm DB shared buffers and existing pool independently in both modes. Not an
# application cache: each measured render still runs actual SQL and CPU paint.
_,warm=request(path,body)
records=[];raw=None
for _ in range(3):
    st=stats();before=pg_stats();t=time.perf_counter();headers,data=request(path,body)
    elapsed=(time.perf_counter()-t)*1000;after=pg_stats();end=stats()
    native=pg_delta(before,after)
    changes={k:end[k]-st[k] for k in ('queries_started','queries_completed','batch_queries_started','batch_queries_completed','batch_fallbacks')}
    assert changes['queries_started']==changes['queries_completed']==native['spatial_calls'] and changes['batch_fallbacks']==0,(native,changes)
    rid=int(headers['x-map-request-id']);timing=renderer_timing(rid,native['spatial_calls'])
    assert data==warm
    if raw is None:raw=data
    else:assert raw==data
    records.append({'request_id':rid,'full_client_png_ms':elapsed,**changes,**native,**timing})
assert raw is not None
(a.out/f'phase-{a.phase}.png').write_bytes(raw)
report={'mode':a.mode,'phase':a.phase,'source':'checksummed real Tula extract; no user database',
    'geography':'Tula, Russia','tile':[z,x,y],'layers':[l['id'] for l in visible],
    'attribution':health['attribution'],'sha256':sha(raw),'rounds':records}
(a.out/f'phase-{a.phase}.json').write_text(json.dumps(report,indent=2))
print('SQL latency phase',a.phase,a.mode,'native calls + DB planning/execution + renderer round trip + full PNG',json.dumps(records))
