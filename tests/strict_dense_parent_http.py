"""Synthetic dense managed PBF: complete strict cache, no child SQL, exact independent PNGs."""
import argparse,collections,concurrent.futures,hashlib,json,math,subprocess,time
from pathlib import Path
from urllib.request import Request,urlopen
from urllib.error import HTTPError
p=argparse.ArgumentParser();p.add_argument('base');p.add_argument('phase',choices=['cold','warm','direct','compare']);p.add_argument('out',type=Path);p.add_argument('--db');p.add_argument('--renderer');a=p.parse_args();a.out.mkdir(parents=True,exist_ok=True)
project='/api/projects/dense-proof';lon,lat=36.006,51.004
zooms=(15,18,20,22)
if a.phase=='compare':
    oracle=json.loads((a.out/'direct'/'direct.json').read_text())
    hashes={tuple(r['xyz']):r for r in oracle['rows']}
    result={'matched':0,'phases':{}}
    for phase in ('cold','warm'):
        d=json.loads((a.out/phase/(phase+'.json')).read_text())
        for r in d['rows']:
            o=hashes[tuple(r['xyz'])]
            assert r['status']==o['status']==200 and not r['partial'] and not o['partial'] and r['sha256']==o['sha256'] and r['cache']!='HIT',(phase,r,o)
            result['matched']+=1
        assert d['sql'].get('child',0)==0,d
        if phase=='warm':assert not any(d['sql'].values()),d['sql']
        dense=[e for e in d['events'] if e.get('selected_rows',0)>20000]
        assert dense and all(e.get('reserved_mib',0)>0 for e in dense),(phase,d['events'])
        result['phases'][phase]={'sql':d['sql'],'rows':d['rows'],'dense':dense}
    (a.out/'dense-summary.json').write_text(json.dumps(result,indent=2));print('DENSE_PARENT_HTTP_PASS',json.dumps(result)[:18000]);raise SystemExit
assert a.db and a.renderer
def fetch(path,body=None):
 req=Request(a.base+path,data=None if body is None else json.dumps(body).encode(),method='GET' if body is None else 'POST',headers={'Content-Type':'application/json'})
 start=time.perf_counter()
 try:r=urlopen(req,timeout=100)
 except HTTPError as e:r=e
 with r:return r.code,{k.lower():v for k,v in r.headers.items()},r.read(),(time.perf_counter()-start)*1000
def obj(path):
 code,_,data,_=fetch(path);assert code==200,(path,code);return json.loads(data)
def db():
 q="""SELECT coalesce(json_agg(s),'[]'::json) FROM (SELECT queryid::text,CASE WHEN query LIKE '%planet_osm_%' AND query LIKE '%WITH search AS%' THEN CASE WHEN query LIKE '%postgis_geos_version%' THEN 'parent' ELSE 'child' END ELSE 'other' END AS class,calls FROM pg_stat_statements WHERE dbid=(SELECT oid FROM pg_database WHERE datname=current_database()) AND userid=(SELECT oid FROM pg_roles WHERE rolname='region_reader')) s;"""
 raw=subprocess.check_output(['docker','exec','-i',a.db,'psql','-XAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','regional'],input=q,text=True,timeout=90).strip()
 return {r['queryid']:r for r in json.loads(raw)}
def delta(before,after):
 out=collections.Counter()
 for id,r in after.items():out[r['class']]+=r['calls']-before.get(id,{}).get('calls',0)
 return dict(out)
def tile(z):
 n=2**z;return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)*n/2)
def active(z):return [l for l in layers if l['visible'] and l['opacity']>0 and l['min_zoom']<=z<=l['max_zoom']]
def render(task):
 name,z,dx=task;x,y=tile(z);x+=dx;selected=active(z)
 body={'layers':[{'id':l['id']} for l in selected],'renderer':'cpu','recover_sources':True}
 ix=next(i for i,l in enumerate(selected)if l['kind']=='postgis' and l.get('style'))
 body['layers'][ix]['style']=selected[ix]['style']
 code,heads,raw,ms=fetch(project+f'/composite/{z}/{x}/{y}.png',body)
 if code==200:assert raw.startswith(bytes.fromhex("89504e470d0a1a0a"))
 return {'name':name,'xyz':[z,x,y],'status':code,'partial':heads.get('x-map-partial','').lower()=='true','cache':heads.get('x-map-cache'),'request_id':int(heads['x-map-request-id']) if 'x-map-request-id' in heads else None,'sha256':hashlib.sha256(raw).hexdigest()if code==200 else None,'ms':ms,'layers':len(selected),'error':raw.decode(errors='replace')[:400] if code!=200 else None}
layers=obj(project+'/layers');h=obj(project+'/healthz')['postgis_query_cache']['parent']
if a.phase=='direct':assert not h['enabled']
else:assert h['interactive_policy']=='strict' and h['strict_anchor']==14
x,y=tile(18);dx=1 if x%16<15 else -1;assert (x+dx)//16==x//16
tasks=[(f'z{z}',z,0) for z in zooms]+[('neighbor-z18',18,dx)]
start=db();rows=[]
if a.phase=='warm':
 with concurrent.futures.ThreadPoolExecutor(4) as pool:rows=list(pool.map(render,tasks*2))
else:rows=list(map(render,tasks))
events=[];byid={r['request_id']:r for r in rows if r['request_id'] is not None}
for line in subprocess.check_output(['docker','logs',a.renderer],stderr=subprocess.STDOUT,text=True,timeout=60).splitlines():
 try:f=json.loads(line).get('fields',{})
 except ValueError:continue
 if f.get('request_id') in byid and f.get('message')=='strict_parent_paged_selected':events.append({k:f[k] for k in ('selected_rows','bytes','reserved_mib','pages','read_pages','packed_pages','disk_ms','selection_ms','request_id') if k in f})
result={'phase':a.phase,'sql':delta(start,db()),'rows':rows,'events':events}
(a.out/(a.phase+'.json')).write_text(json.dumps(result,indent=2));print('DENSE_PHASE',json.dumps(result)[:20000])
assert all(r['status']==200 and not r['partial'] for r in rows),rows
