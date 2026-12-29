#!/usr/bin/env python3
"""Actual live saved-project Tegola PNG/PBF route witness.

Run against an isolated generated project/readonly PostGIS fixture with the
compiler's exact manifest/bindings and a started persistent Go worker. The
warm phase may run after stopping that worker and restarting the server.
"""
import argparse,hashlib,io,json,pathlib,subprocess,urllib.parse,urllib.request,urllib.error,time
from PIL import Image
p=argparse.ArgumentParser()
p.add_argument('base');p.add_argument('project');p.add_argument('revision');p.add_argument('manifest',type=pathlib.Path);p.add_argument('cache',type=pathlib.Path)
p.add_argument('container');p.add_argument('layers');p.add_argument('output',type=pathlib.Path);p.add_argument('--warm',action='store_true');p.add_argument('--prepared',action='store_true');p.add_argument('--invalidate-pointer',type=pathlib.Path)
a=p.parse_args();a.output.mkdir(parents=True,exist_ok=True)
manifest=json.loads(a.manifest.read_text());map_id=manifest['map'];cap=manifest['cache_maxzoom']
assert cap==14,'fixture is one native z14 source with high descendants'
prefix='/api/projects/'+a.project
q=urllib.parse.urlencode({'map':map_id,'rev':a.revision})
ids=a.layers.split(',')
def call(path,body=None):
    req=urllib.request.Request(a.base+prefix+path,data=None if body is None else json.dumps(body).encode(),method='GET' if body is None else 'POST',headers={'Content-Type':'application/json'})
    tick=time.perf_counter()
    try:r=urllib.request.urlopen(req,timeout=60)
    except urllib.error.HTTPError as e:r=e
    with r:return r.status,r.headers,r.read(),(time.perf_counter()-tick)*1000
def stats():
    sql="""SELECT coalesce(sum(calls) FILTER (WHERE query ILIKE '%ST_AsMVT%'),0),coalesce(sum(calls) FILTER (WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT ILIKE '%ST_AsMVT%'),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query NOT ILIKE '%pg_stat_statements%'"""
    s=subprocess.check_output(['docker','exec',a.container,'psql','-XAt','-U','postgres','-d','map_test','-c',sql],text=True).strip()
    return tuple(map(int,s.split('|')))
def sha(b):return hashlib.sha256(b).hexdigest()
body={'layers':[{'id':i}for i in ids],'renderer':'cpu','recover_sources':True}
def png(x,y,extra=None):
    code,h,data,ms=call(f'/composite/18/{x}/{y}.png',{**body,**(extra or {})})
    assert code==200 and h.get('X-Map-Partial')!='true' and data.startswith(b'\x89PNG\r\n\x1a\n'),(code,data[:400])
    return {'hit':h.get('X-Map-Cache'),'sha256':sha(data),'ms':ms},data
before=stats()
first,png1=png(80008,80008)
assert first['hit']==('HIT' if a.warm else 'MISS'),first
mid=stats()
assert mid[0]-before[0]==(0 if a.warm or a.prepared else 1) and mid[1]==before[1],(before,mid)
second,png2=png(80008,80008);assert second['hit']=='HIT' and png1==png2
sibling,png3=png(80009,80008)
assert sibling['hit']==('HIT' if a.warm else 'MISS'),sibling
code,h,raw,ms=call('/tegola/tiles/14/5000/5000.pbf?'+q);assert code==200 and h.get('Content-Encoding')=='gzip'
file=a.cache/map_id/'14'/'5000'/'5000';proof=json.loads(file.with_name('5000.rms-proof.json').read_text())
assert raw==file.read_bytes() and sha(raw)==proof['sha256']
assert stats()==mid,'warm PNG and raw MVT unexpectedly performed source SQL'
# The actual expanded render uses one verified parent, not a mosaic of
# independently clipped source tiles. This controlled fixture has no label
# collisions; compare all cropped pixels against independent native XYZ/WMS.
def meta(z,x,y,span=2,**extra):
    args={'layers':','.join(ids),'renderer':'cpu','span':span,'buffer':4,'priorities':','.join(map(str,range(len(ids)))),**extra}
    return call(f'/metatiles/{z}/{x}/{y}.png?'+urllib.parse.urlencode(args))
def rgba(data,size):
    im=Image.open(io.BytesIO(data)).convert('RGBA');assert im.size==(size,size);return im
def wms(z,x,y,span):
    o=20037508.342789244;step=2*o/(2**z);bbox=(-o+x*step,o-(y+span)*step,-o+(x+span)*step,o-y*step)
    q=urllib.parse.urlencode({'SERVICE':'WMS','VERSION':'1.1.1','REQUEST':'GetMap','SRS':'EPSG:3857','BBOX':','.join(map(str,bbox)),'WIDTH':span*256,'HEIGHT':span*256,'LAYERS':','.join(ids),'STYLES':'','FORMAT':'image/png','TRANSPARENT':'TRUE','DECLUTTER':'shared','BUFFER':4,'PRIORITIES':','.join(map(str,range(len(ids)))),'renderer':'cpu'})
    code,_,data,_=call('/wms?'+q);assert code==200,(code,data[:400]);return rgba(data,span*256)
metatile_report={}
for span in (2,4):
    z=18;x=y=80008
    code,h,data,elapsed=meta(z,x,y,span);assert code==200 and h.get('X-Map-Cache')==('HIT' if a.warm else 'MISS'),(span,code,data[:400] if code!=200 else h)
    image=rgba(data,span*256);assert image.getchannel('A').getbbox()
    metatile_report[str(span)]={'sha256':sha(data),'ms':elapsed}
    for dx,dy in ((0,0),(span-1,span-1),(1,0)):
        code,h,crop,_=meta(z,x,y,span,crop_x=dx,crop_y=dy);assert code==200 and h.get('X-Map-Cache')=='HIT'
        expected=image.crop((dx*256,dy*256,(dx+1)*256,(dy+1)*256))
        assert rgba(crop,256).tobytes()==expected.tobytes(),(span,dx,dy,'expanded crop')
        _,native=png(x+dx,y+dy)
        assert rgba(native,256).tobytes()==expected.tobytes(),(span,dx,dy,'controlled native XYZ parity')
        assert wms(z,x+dx,y+dy,1).tobytes()==expected.tobytes(),(span,dx,dy,'independent WMS parity')
    assert wms(z,x,y,span).tobytes()==image.tobytes(),(span,'expanded exact WMS fixture')
    (a.output/f'live-metatile-{span}.png').write_bytes(data)
assert stats()==mid,'covered warm expanded source performed SQL'
# Unsupported multi-key viewport and insufficient full requested halo are
# rejected before any source SQL or proof publication.
proofs=set(a.cache.rglob('*.rms-proof.json'))
for z,x,y,span,reason in [(14,5000,5000,2,'tegola_metatile_multiple_keys'),(18,80000,80000,4,'tegola_coverage')]:
    code,_,error,_=meta(z,x,y,span);assert code==422 and json.loads(error)['code']==reason,(code,error[:400])
assert stats()==mid and set(a.cache.rglob('*.rms-proof.json'))==proofs,'rejected viewport built source data'
# Real independent nonempty cold parent. Four native cells still make one
# producer call+durable proof, and restart/repeat make no source SQL.
code,h,data,elapsed=meta(18,80056,80008,2)
assert code==200 and rgba(data,512).getchannel('A').getbbox() and h.get('X-Map-Cache')==('HIT' if a.warm else 'MISS'),(code,h,data[:100])
new_mid=stats();assert new_mid[0]-mid[0]==(0 if a.warm else 1) and new_mid[1]==mid[1],(mid,new_mid)
code,h,again,_=meta(18,80056,80008,2);assert code==200 and h.get('X-Map-Cache')=='HIT' and again==data and stats()==new_mid
cold_proof=a.cache/map_id/'14'/'5003'/'5000.rms-proof.json';assert cold_proof.is_file()
metatile_report['cold_other_parent']={'sha256':sha(data),'ms':elapsed,'mvt_sql':new_mid[0]-mid[0]}
(a.output/('metatile-warm.json' if a.warm else 'metatile-cold.json')).write_text(json.dumps(metatile_report,indent=2))
if a.warm:
    prior=json.loads((a.output/'metatile-cold.json').read_text());assert all(prior[k]['sha256']==v['sha256'] for k,v in metatile_report.items())
print('TEGOLA_EXPANDED_SINGLE_KEY_PASS',json.dumps(metatile_report),flush=True)
mid=new_mid
assert call('/tegola/tiles/18/80008/80008.pbf?'+q)[0] in (400,422)
assert call('/tegola/tiles/14/5000/5000.pbf?'+urllib.parse.urlencode({'map':map_id,'rev':'stale'}))[0]==409
assert call('/mvt-composite/18/80008/80008.pbf?'+urllib.parse.urlencode({'layers':','.join(ids)}))[0] in (400,422)
code,_,_,_=call('/composite/18/80008/80008.png',{**body,'fresh':True})
assert code==422,code
# Frozen refresh rejection must not evict an otherwise valid immutable PNG.
after_rejected,pg=png(80008,80008);assert after_rejected['hit']=='HIT' and pg==png1,after_rejected
assert stats()==mid,'unsupported refresh or stale query fell back to old SQL' 
if a.invalidate_pointer:
    pointer=a.invalidate_pointer;parked=pointer.with_name('active.test-parked.json')
    assert pointer.is_file() and not parked.exists()
    pointer.rename(parked)
    try:
        assert call('/composite/18/80008/80008.png',body)[0] in (409,503)
        assert call('/tegola/tiles/14/5000/5000.pbf?'+q)[0] in (409,503)
        assert stats()==mid,'invalid activation fell back to old SQL'
    finally:parked.rename(pointer)
result={'warm':a.warm,'prepared':a.prepared,'map':map_id,'anchor':[14,5000,5000],'raw_sha256':sha(raw),'first':first,'repeat':second,'sibling':sibling,'mvt_ms':ms,'mvt_sql':(mid[0]-before[0])-metatile_report['cold_other_parent']['mvt_sql'],'old_sql':mid[1]-before[1],'pointer_fenced':bool(a.invalidate_pointer)}
(a.output/('live-warm.json' if a.warm else 'live-cold.json')).write_text(json.dumps(result,indent=2))
if a.warm:
    prior=json.loads((a.output/'live-cold.json').read_text())
    assert result['raw_sha256']==prior['raw_sha256'] and result['first']['sha256']==prior['first']['sha256'] and result['sibling']['sha256']==prior['sibling']['sha256'],'restart data/PNG bytes differ'
print('TEGOLA_LIVE_PROJECT_PASS',json.dumps(result))
