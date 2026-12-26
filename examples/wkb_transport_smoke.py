"""Actual full-regional map HTTP parity for legacy and WKB data transport.
Run twice against the same imported generation with source cache off; draft
opacity bypasses final PNG caching. Query/decode timings are captured separately
from server postgis_transport debug logs by CI.
"""
import json, math, sys, time, urllib.request, statistics, subprocess
from hashlib import sha256
from pathlib import Path
from PIL import Image
from io import BytesIO

mode,base,out_dir,generation=sys.argv[1:]
assert len(generation)==16 and all(c in '0123456789abcdef' for c in generation)
assert mode in ('geojson','wkb')
out=Path(out_dir);out.mkdir(parents=True,exist_ok=True)
def get(path,body=None):
    req=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),headers={} if body is None else {'Content-Type':'application/json'})
    started=time.perf_counter()
    with urllib.request.urlopen(req,timeout=60) as response:
        assert response.status==200
        data=response.read()
    return data,round((time.perf_counter()-started)*1000,3)
layers={l['id']:l for l in json.loads(get('/layers')[0])}
def xy(z,lon=37.62,lat=54.19):
    n=2**z
    return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
results={}
# Individual non-empty overview/detail layers plus full composites at coarse
# and mid zoom; identical current styles and source data in both runs.
cases=[(4,'overview-places'),(5,'overview-places'),(7,'overview-water'),(9,'overview-major-roads'),(12,'major-roads'),(15,'buildings'),(16,'buildings'),(4,'composite'),(7,'composite'),(12,'composite')]
for z,layer in cases:
    x,y=xy(z)
    ids=[layer] if layer!='composite' else [k for k,l in layers.items() if l['visible'] and l['min_zoom']<=z<=l['max_zoom']]
    assert ids and all(k in layers for k in ids),(z,layer,ids)
    body={'layers':[{'id':k,'opacity':layers[k]['opacity']} for k in ids],'renderer':'cpu','buffer':4,'priorities':list(range(len(ids)))}
    times=[];checksum=None
    for repeat in range(2):
        data,ms=get(f'/composite/{z}/{x}/{y}.png',body)
        assert data.startswith(b'\x89PNG\r\n\x1a\n'),(z,layer)
        im=Image.open(BytesIO(data)).convert('RGBA');assert im.size==(256,256)
        if layer in ('major-roads','buildings'):
            assert im.getchannel('A').getbbox(),(z,layer,'expected real geometry')
        digest=sha256(data).hexdigest()
        assert checksum is None or digest==checksum,(z,layer,'repeat parity')
        checksum=digest;times.append(ms)
    results[f'{z}-{layer}']={'sha256':checksum,'http_ms':times,'median_ms':statistics.median(times)}
    (out/f'wkb-{mode}-{z}-{layer}.png').write_bytes(data)
    print(mode,z,layer,'HTTP ms',times,'sha256',checksum,flush=True)
(out/f'wkb-{mode}-http.json').write_text(json.dumps(results,indent=2))
if mode=='wkb':
    before=json.loads((out/'wkb-geojson-http.json').read_text())
    assert before.keys()==results.keys()
    for k in results:assert results[k]['sha256']==before[k]['sha256'],(k,'WKB/legacy pixel parity')
    print('REAL TULA WKB/LEGACY PNG BYTE PARITY PASS',len(results),'cases',flush=True)

    # A matched SQL pair also measures actual DB execution independent of
    # network and client decode. Same predicates, no DDL or data mutation.
    table='"map_region_'+generation+'"."planet_osm_polygon"'
    def read_sql(statement):
        cmd=['docker','compose','exec','-T','db','psql','-XqAt','-U','postgres','-d','regional','-v','ON_ERROR_STOP=1','-c',"BEGIN READ ONLY; SET LOCAL statement_timeout='30s'; "+statement+"; COMMIT;"]
        return json.loads(subprocess.check_output(cmd,text=True))
    plans={}
    for z,kind in [(9,'water'),(14,'building'),(16,'building')]:
        x,y=xy(z);n=2**z
        lat=lambda k:math.degrees(math.atan(math.sinh(math.pi*(1-2*k/n))))
        box=f"ST_Transform(ST_MakeEnvelope({360*x/n-180},{lat(y+1)},{360*(x+1)/n-180},{lat(y)},4326),3857)"
        geometry="ST_SimplifyPreserveTopology(t.way,60)" if kind=='water' else "t.way"
        filt=f"t.kind='{kind}'"
        if kind=='water':filt+=" AND t.category IN ('water','riverbank','reservoir','bay')"
        props="(SELECT to_jsonb(p.*) FROM (SELECT t.osm_id,t.osm_type,t.id,t.name,t.kind,t.category,t.tags,t.label_priority,t.overview) p)"
        where=f"FROM {table} t WHERE t.way && {box} AND ST_Intersects(t.way,{box}) AND {filt} LIMIT 20001"
        legacy=f"""WITH matched AS MATERIALIZED(SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform({geometry},4326),9,0)::jsonb,'properties',{props}) feature {where}),
          stat AS(SELECT count(*) n,COALESCE(sum(octet_length(feature::text)),0) bytes FROM matched)
          SELECT n,bytes,(SELECT jsonb_build_object('type','FeatureCollection','features',COALESCE(jsonb_agg(feature),'[]'::jsonb))::text FROM matched WHERE stat.n<20001 AND stat.bytes<=33553408) FROM stat"""
        binary=f"""WITH matched AS MATERIALIZED(SELECT ST_AsBinary(ST_Transform({geometry},4326),'NDR') wkb,({props})::text props {where}),
          stat AS(SELECT count(*) n,COALESCE(sum(octet_length(wkb)::bigint+octet_length(props)+64),0) bytes FROM matched)
          SELECT n,bytes,wkb,props FROM stat LEFT JOIN matched ON stat.n<20001 AND stat.bytes<=33553408"""
        a=read_sql('EXPLAIN (ANALYZE,BUFFERS,FORMAT JSON) '+legacy)[0]
        b=read_sql('EXPLAIN (ANALYZE,BUFFERS,FORMAT JSON) '+binary)[0]
        count=read_sql(f"SELECT json_build_object('n',count(*)) FROM (SELECT t.id {where}) m")['n']
        assert 0<count<20001,(z,kind,count)
        plans[f'{z}-{kind}']={'count':count,'legacy_db_ms':a['Execution Time'],'wkb_db_ms':b['Execution Time'],'legacy_plan':a,'wkb_plan':b}
        print('actual Tula DB execution',z,kind,count,a['Execution Time'],b['Execution Time'],flush=True)
    (out/'wkb-postgis-query-plans.json').write_text(json.dumps(plans,indent=2))
