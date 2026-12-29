#!/usr/bin/env python3
"""Actual sparse Tegola XYZ detail tiers: one logical z14 region, one physical
cap per generation, 256 descendants of its single z18 tile. No fake SQL/cache
counts and no claim that a z14 MVT preserves high-zoom source geometry.
"""
import hashlib,json,os,pathlib,subprocess,sys,tempfile
import tegola_shared_live as shared
ROOT,OUT=shared.ROOT,shared.OUT
def create_fixture():
    shared.query("""
CREATE TABLE map_tile_test.sparse_dense(active boolean NOT NULL,name text,rank integer,geom geometry(Point,3857) NOT NULL);
INSERT INTO map_tile_test.sparse_dense
SELECT true,'point-'||i,i,ST_Translate(ST_Centroid(ST_TileEnvelope(14,5000,5000)),((i%245)-122)*2.5,((i/245)-122)*2.5)::geometry(Point,3857) FROM generate_series(1,60001) AS i;
CREATE INDEX ON map_tile_test.sparse_dense USING gist(geom);
ANALYZE map_tile_test.sparse_dense;
GRANT SELECT(active,name,rank,geom) ON map_tile_test.sparse_dense TO map_reader;
""")
    n=int(shared.query("SELECT count(*) FROM map_tile_test.sparse_dense"));assert n==60001
    print('TEGOLA_SPARSE_REAL_DENSE_SOURCE',n,'points inside logical z14 region',flush=True)
def spec():
    return {'project':'sparse-tier','source_id':'readonly','data_revision':'sparse-dense-v1','layers':[{'id':'dense','schema':'map_tile_test','table':'sparse_dense',
      'geometry':'geom','geometry_type':'Point','srid':3857,'filters':[{'column':'active','op':'eq','value':True}],
      'fields':{'name':'String','rank':'Number','active':'Boolean'},
      'style':{'fill':[0,0,0,0],'stroke':[0,0,0,0],'point':[1,0.4,0.1,1],'width':0,'radius':2}}]}
def run_rust(exp,cache,sock,out,warm=False,reject=False):
    env=os.environ.copy();env.pop('RUSTMAP_TEGOLA_SPARSE_WARM',None);env.pop('RUSTMAP_TEGOLA_SPARSE_REJECT',None)
    env.update(RUSTMAP_TEGOLA_IPC_MANIFEST=str(exp/'export.json'),RUSTMAP_TEGOLA_IPC_CACHE=str(cache),RUSTMAP_TEGOLA_IPC_SOCKET=str(sock),RUSTMAP_TEGOLA_IPC_OUTPUT=str(out))
    if warm:env['RUSTMAP_TEGOLA_SPARSE_WARM']='1'
    if reject:env['RUSTMAP_TEGOLA_SPARSE_REJECT']='1'
    subprocess.run(['cargo','test','--locked','--test','tegola_sparse_tiers','--','--nocapture'],cwd=ROOT,env=env,check=True)
def inspect(cache,meta,anchors):
    base=cache/meta['map'];actual={}
    for file in base.rglob('*'):
        if not file.is_file() or file.name.endswith('.rms-proof.json'):continue
        rel=str(file.relative_to(base));raw=file.read_bytes();p=json.loads(pathlib.Path(str(file)+'.rms-proof.json').read_text())
        d=hashlib.sha256(raw).hexdigest();assert p['map']==meta['map'] and p['sha256']==d and p['bytes']==len(raw) and p['key']==f"{meta['map']}/{rel}"
        actual[rel]=[len(raw),d]
    assert actual==anchors,(len(actual),len(anchors))
    proofs=list(base.rglob('*.rms-proof.json'));assert len(proofs)==len(actual)
    return {'physical_writes':len(actual),'raw_disk_bytes':sum(x[0] for x in actual.values()),'proof_disk_bytes':sum(p.stat().st_size for p in proofs)}
def run():
    create_fixture();results={}
    with tempfile.TemporaryDirectory() as td:
        root=pathlib.Path(td);cache=root/'cache';cache.mkdir(mode=0o700);ipc=root/'ipc';ipc.mkdir(mode=0o700)
        for cap in (14,18,19,20,22):
            d=root/f'cap{cap}';d.mkdir();manifest=d/'manifest.json';manifest.write_text(json.dumps(spec()));exp=d/'export';out=OUT/f'sparse-cap{cap}';out.mkdir()
            subprocess.run([sys.executable,str(ROOT/'tools/export_tegola.py'),str(manifest),str(exp),'--base-url','http://127.0.0.1:8080','--cache-maxzoom',str(cap)],check=True)
            meta=json.loads((exp/'export.json').read_text())
            policy=meta['source_manifest']['anchor_policy'];assert policy=={'logical_region_zoom':14,'physical_maxzoom':cap,'addressing':'sparse_actual_xyz'}
            with shared.generator(ipc,exp,cache,f'sparse{cap}') as sock:
                before=shared.count();run_rust(exp,cache,sock,out,reject=cap==14);after=shared.count()
                if cap==14:
                    assert after-before==1 and not list((cache/meta['map']).rglob('*.rms-proof.json'))
                    pending=cache/f".pending-{meta['map']}";assert not list(pending.glob('*.pbf.gz'))
                    results[str(cap)]={'cold_mvt_sql':1,**json.loads((out/'reject.json').read_text())}
                    continue
                cold=json.loads((out/'cold.json').read_text());expected=4**(cap-18)
                assert cold['physical_keys']==expected and after-before==expected,(cap,after-before,expected)
                disk=inspect(cache,meta,cold['anchors']);assert disk['physical_writes']==expected
            before=shared.count();run_rust(exp,cache,ipc/f'sparse{cap}.sock',out,warm=True);assert shared.count()==before
            warm=json.loads((out/'warm.json').read_text());assert cold['anchors']==warm['anchors'] and inspect(cache,meta,warm['anchors'])==disk
            results[str(cap)]={'cold_mvt_sql':expected,'warm_mvt_sql':0,**disk,
              'cold_wall_ms':cold['cold_or_warm_acquire_wall_ms'],'warm_wall_ms':warm['cold_or_warm_acquire_wall_ms'],
              'cold_p95_ms':cold['request_p95_ms'],'warm_p95_ms':warm['request_p95_ms'],
              'cold_native_samples':cold['samples'],'warm_native_samples':warm['samples']}
    (OUT/'sparse-tier-comparison.json').write_text(json.dumps(results,indent=2))
    print('TEGOLA_REAL_SPARSE_TIER_COMPARISON',json.dumps(results),flush=True)
if __name__=='__main__':run()
