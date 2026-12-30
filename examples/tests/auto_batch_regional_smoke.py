"""Measure ordinary automatic SQL batching on actual regional cartography.

No altered style paint, authored query groups, user data changes or geometry copies.
The disposable external oracle catalog uses the same source relation and typed predicates.
The actual disposable CI Tula PBF is already imported; existing Soviet style
is read-only. Compare identical tile payloads with source and PNG cache off.
"""
import hashlib,json,math,statistics,sys,time,urllib.error,urllib.request
from pathlib import Path

base,mode,out=sys.argv[1:];assert mode in ('off','on')
out=Path(out);out.mkdir(parents=True,exist_ok=True)
project='/api/projects/ci-soviet-civil'
def call(path,body=None):
    req=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),
        method='GET' if body is None else 'POST',headers={'Content-Type':'application/json'})
    try:
        with urllib.request.urlopen(req,timeout=180) as r:return r.read()
    except urllib.error.HTTPError as error:
        # Keep the actual route/status and bounded operator error. Never print
        # a response that might contain credentials or a connection string.
        message=error.read(1024).decode('utf-8','replace')
        if any(s in message.lower() for s in ('password','postgres://','postgresql://','token','dsn','secret','host=')):
            message='(sensitive diagnostic omitted)'
        raise RuntimeError(f'{req.method} {path}: HTTP {error.code}: {message}') from None
def js(path):return json.loads(call(path))
def stats():return js(project+'/healthz')['postgis_source']
assert js('/healthz')['tegola_cache']['available'] is False
if 'ci-soviet-civil' not in {p['id'] for p in js('/api/projects')['projects']}:
    created=json.loads(call(project,{'title':'External direct Soviet oracle','preset':'soviet-civil'}));assert created['applied']
health=js(project+'/healthz')
assert 'OpenStreetMap' in health['attribution']
assert stats()['auto_batch']==(mode=='on') and stats()['provider']=='direct_or_tegola'
assert not health['tegola_cache']['available'] and not health['disk_tile_cache']['enabled'] and not health['raster_source_cache']['enabled']
layers=js(project+'/layers')
# Physical schema classification must retain the full heritage layer set
# with the explicit external alias, not silently apply generic paint.
assert {'preset-wetland-water','preset-places-localities','preset-surface-orchard'}<=set(l['id'] for l in layers),[l['id'] for l in layers]
assert js(project+'/healthz')['tegola_cache']['available'] is False
print('EXTERNAL_ALIAS_SOVIET_PRESET_PASS',len(layers),'layers; rich surface/settlement/wetland overlays; unmanaged external SQL only')
z=17;n=2**z;lon,lat=37.62,54.19
x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
visible=[l for l in layers if l['visible'] and l['opacity']>0 and l['min_zoom']<=z<=l['max_zoom']]
assert sum(l['kind']=='postgis' for l in visible)>=8
# Same saved appearance exactly. Opacity overrides equal saved opacity force
# the draft rendering path (no PNG cache); source cache explicitly off.
body={'layers':[{'id':l['id'],'opacity':l['opacity']} for l in visible],
      'priorities':list(range(len(visible))),'renderer':'cpu'}
path=project+f'/composite/{z}/{x}/{y}.png'
records=[];raw=None
for _ in range(3):
    before=stats();start=time.perf_counter();data=call(path,body)
    elapsed=(time.perf_counter()-start)*1000;after=stats()
    if raw is None:raw=data
    else:assert raw==data
    records.append({'ms':elapsed,
        **{k:after[k]-before[k] for k in ('queries_started','queries_completed','batch_queries_started','batch_queries_completed','batch_fallbacks')}})
assert raw is not None
(out/(mode+'.png')).write_bytes(raw)
report={'mode':mode,'attribution':health['attribution'],'geography':'Actual Tula regional fixture (Russia)',
    'zoom':z,'x':x,'y':y,'layers':[l['id'] for l in visible],'spatial_layers':sum(l['kind']=='postgis' for l in visible),
    'sha256':hashlib.sha256(raw).hexdigest(),'rounds':records,'median_ms':statistics.median(r['ms'] for r in records)}
(out/(mode+'.json')).write_text(json.dumps(report,indent=2))
if mode=='on':
    old=json.loads((out/'off.json').read_text())
    assert old['layers']==report['layers'] and old['sha256']==report['sha256']
    assert (out/'off.png').read_bytes()==raw
    def med(r,key):return statistics.median(v[key] for v in r['rounds'])
    assert med(report,'batch_queries_completed')>=1,report
    assert med(report,'queries_started')<med(old,'queries_started'),(old,report)
    report['before_sql']=med(old,'queries_started');report['after_sql']=med(report,'queries_started')
    report['measured_speedup']=old['median_ms']/report['median_ms']
    (out/'comparison.json').write_text(json.dumps({'before':old,'after':report},indent=2))
    print('ACTUAL REGIONAL AUTOMATIC BATCH:',report['before_sql'],'→',report['after_sql'],
        'renderer spatial SQL attempts; measured request ratio',round(report['measured_speedup'],2),
        'same byte-identical native PNG; wall time reported, not a flaky timing gate.')
else:print('Regional baseline:',report)
