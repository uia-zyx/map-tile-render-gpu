"""Read-only real regional overview SQL oracle and HTTP cold/warm timing.

Run in examples after a real full-region import; no schema or index changes.
The old query is timed separately, not used as a fallback in production.
"""
import json, math, sys, time, subprocess, urllib.request, urllib.parse
from pathlib import Path
from hashlib import sha256
generation, base, out_dir = sys.argv[1:]
assert len(generation)==16 and all(c in '0123456789abcdef' for c in generation)
output=Path(out_dir);output.mkdir(parents=True,exist_ok=True)
table='"map_region_'+generation+'"."planet_osm_polygon"'
def sql(statement):
    cmd=['docker','compose','exec','-T','db','psql','-XAt','-U','postgres','-d','regional','-v','ON_ERROR_STOP=1','-c',
         "BEGIN READ ONLY; SET LOCAL statement_timeout='30s'; "+statement+"; COMMIT;"]
    result=subprocess.check_output(cmd,text=True)
    # Command tags are emitted by psql unless -q; remove only known tags.
    return json.loads('\n'.join(line for line in result.splitlines() if line not in ('BEGIN','SET','COMMIT')))
def tile(z):
    n=2**z
    x=int((37.62+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(54.19)))/math.pi)/2*n)
    return x,y
def tile_bounds(z):
    x,y=tile(z);n=2**z
    x0=360*x/n-180;x1=360*(x+1)/n-180
    lat=lambda k:math.degrees(math.atan(math.sinh(math.pi*(1-2*k/n))))
    # Conservative padded bounding box matching representative viewport.
    return x0,lat(y+1),x1,lat(y)
def query(z,layer,optimized,oracle=False):
    w,s,e,n=tile_bounds(z)
    bbox=f'ST_Transform(ST_MakeEnvelope({w},{s},{e},{n},4326),3857)'
    native_area='(ST_XMax(Box3D(t.way))-ST_XMin(Box3D(t.way)))*(ST_YMax(Box3D(t.way))-ST_YMin(Box3D(t.way)))'
    threshold=.95*(2 if layer=='other' else 1)*(40075016.685578488/256/(2**z))**2
    if layer=='other':
        categories="'2'"+(",'3'" if z>=5 else "")+(",'4'" if z>=6 else "")
        predicate="t.kind NOT IN ('landuse','green','water','building','natural','boundary') AND jsonb_typeof(t.tags->'admin_level')='string' AND t.tags->>'admin_level' COLLATE \"C\" IN ("+categories+")"
    else:
        categories="'sea','ocean'"+(",'bay'" if z>=5 else "")+(",'water','riverbank'" if z>=7 else "")
        field="t.category" if optimized else "(CASE WHEN jsonb_typeof(to_jsonb(t.category))='string' THEN to_jsonb(t.category)#>>'{}' END)"
        predicate="t.kind='water' AND "+field+" COLLATE \"C\" IN ("+categories+")"
    props="(SELECT to_jsonb(props.*) FROM (SELECT t.osm_id,t.osm_type,t.id,t.name,t.kind,t.category,t.tags,t.label_priority,t.overview) props)" if optimized else "to_jsonb(t)-'way'"
    extent=f" AND {native_area}>={threshold}" if optimized else ""
    matched=f"""WITH matched AS MATERIALIZED (
        SELECT t.id, {native_area} as box_area,
            jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(ST_SimplifyPreserveTopology(t.way,60),4326),9,0)::jsonb,'properties',{props}) feature
        FROM {table} t WHERE t.way && {bbox} AND ST_Intersects(t.way,{bbox}) AND {predicate}{extent}
    )"""
    if oracle:
        # Legacy rows removed only by style-derived safe bbox rule, then
        # exact IDs + simplified geometry + attributes of all retained rows.
        return matched+f" SELECT json_build_object('n',count(*),'digest',md5(COALESCE(string_agg(feature::text,'' ORDER BY id),''))) FROM matched WHERE box_area>={threshold}"
    return matched+" SELECT json_build_object('n',count(*),'bytes',COALESCE(sum(octet_length(feature::text)),0)) FROM matched"
count=sql(f'SELECT json_build_object(\'polygons\',count(*)) FROM {table}')
assert count['polygons']>10000,count
results={'dataset':count,'plans':{},'http':{}}
for z in (4,5,7):
    for layer in ('other','water'):
        key=f'{layer}-z{z}'
        before=query(z,layer,False)
        after=query(z,layer,True)
        legacy_plan=sql('EXPLAIN (ANALYZE,BUFFERS,FORMAT JSON) '+before)[0]
        fast_plan=sql('EXPLAIN (ANALYZE,BUFFERS,FORMAT JSON) '+after)[0]
        old=sql(query(z,layer,False,True));new=sql(query(z,layer,True,True))
        assert old==new,(key,old,new)
        results['plans'][key]={'legacy_ms':legacy_plan['Execution Time'],'new_ms':fast_plan['Execution Time'],'retained':new['n'],'legacy_plan':legacy_plan,'new_plan':fast_plan}
        print(key,'SQL legacy/new ms',legacy_plan['Execution Time'],fast_plan['Execution Time'],'exact retained rows',new['n'],flush=True)
def get(path):
    started=time.perf_counter()
    with urllib.request.urlopen(base+path,timeout=60) as response:
        assert response.status==200
        data=response.read()
    return data,round((time.perf_counter()-started)*1000,3)
layers=json.loads(get('/layers')[0])
# A real draft-style preview must not pretend to have a persistent final PNG.
# The same exact source request still hits the independent PostGIS data cache.
x,y=tile(7);url=base+f'/composite/7/{x}/{y}.png'
body=json.dumps({'layers':[{'id':'overview-water','opacity':.9}],'renderer':'cpu','buffer':4,'priorities':[0]}).encode()
def preview():
    started=time.perf_counter()
    req=urllib.request.Request(url,data=body,headers={'Content-Type':'application/json'})
    with urllib.request.urlopen(req,timeout=60) as response:
        return response.read(),response.headers.get('x-map-cache'),round((time.perf_counter()-started)*1000,3)
before=json.loads(get('/healthz')[0])['postgis_query_cache']
p1,h1,t1=preview()
middle=json.loads(get('/healthz')[0])['postgis_query_cache']
p2,h2,t2=preview()
after=json.loads(get('/healthz')[0])['postgis_query_cache']
assert p1==p2 and p1.startswith(b'\x89PNG\r\n\x1a\n')
assert middle['queries_started']>before['queries_started'],(before,middle)
assert after['queries_started']==middle['queries_started'] and after['hits']>middle['hits'],(middle,after)
results['draft_preview']={'first_ms':t1,'repeat_ms':t2,'headers':[h1,h2],'queries_started':[before['queries_started'],middle['queries_started'],after['queries_started']],'source_hits':[before['hits'],middle['hits'],after['hits']]}
print('Real draft preview independent source cache',results['draft_preview'],flush=True)
for z in (4,5,7):
    x,y=tile(z)
    visible=[l['id'] for l in layers if l['visible'] and l['min_zoom']<=z<=l['max_zoom']]
    params=urllib.parse.urlencode(dict(layers=','.join(visible),renderer='cpu',priorities=','.join(map(str,range(len(visible)))),buffer=4))
    url=f'/composite/{z}/{x}/{y}.png?'+params
    cold,cold_ms=get(url);warm,warm_ms=get(url)
    assert cold.startswith(b'\x89PNG\r\n\x1a\n') and cold==warm,(z,'PNG parity')
    (output/f'overview-z{z}.png').write_bytes(cold)
    results['http'][str(z)]={'first_ms':cold_ms,'repeat_ms':warm_ms,'sha256':sha256(cold).hexdigest()}
    print(f'overview z{z} HTTP first/repeat ms {cold_ms} / {warm_ms}',flush=True)
(output/'overview-performance.json').write_text(json.dumps(results,indent=2))
print('REAL REGIONAL OVERVIEW PERFORMANCE PASS',json.dumps({'dataset':count,'http':results['http']}),flush=True)
