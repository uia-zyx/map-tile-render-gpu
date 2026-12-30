#!/usr/bin/env python3
"""Actual group-sharded Go Tegola → native Rust subset proof.
Two overlapping requests have two cold SQL batches, three exact group keys
including the empty layer, no persistent aggregate and warm restart SQL0.
"""
import json,os,pathlib,subprocess,tempfile,hashlib,time
import tegola_shared_live as shared
ROOT,OUT=shared.ROOT,shared.OUT

def cross_process(env,barrier):
    barrier.mkdir(exist_ok=True)
    for path in barrier.iterdir():path.unlink()
    lines=subprocess.check_output(['cargo','test','--locked','--test','tegola_group_shards','--no-run','--message-format=json'],cwd=ROOT,text=True).splitlines()
    artifacts=[json.loads(line) for line in lines if line.startswith('{')]
    binaries=[a['executable'] for a in artifacts if a.get('reason')=='compiler-artifact' and a.get('target',{}).get('name')=='tegola_group_shards' and a.get('executable')]
    assert len(binaries)==1,binaries
    procs=[]
    try:
        for role in ('left','right'):
            local=dict(env,RUSTMAP_GROUP_CROSS_ROLE=role,RUSTMAP_GROUP_CROSS_BARRIER=str(barrier))
            procs.append(subprocess.Popen([binaries[0],'actual_group_shard_cross_process_overlap','--exact','--nocapture'],cwd=ROOT,env=local))
        deadline=time.monotonic()+30
        while not all((barrier/f'{role}.ready').is_file() for role in ('left','right')):
            assert time.monotonic()<deadline and all(p.poll() is None for p in procs),'cross process start barrier'
            time.sleep(.02)
        (barrier/'go').write_text('go')
        assert all(p.wait(timeout=90)==0 for p in procs),'cross process native acquisition failed'
    finally:
        for p in procs:
            if p.poll() is None:p.terminate();p.wait(timeout=10)

def run():
    base={'schema':'map_tile_test','table':'tegola_group_polygons','geometry':'geom','geometry_type':'Polygon','srid':3857,'fields':{},'filters':[],'style':{'fill':[1,0,1,1],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0}}
    points=dict(base,table='tegola_group_points',geometry_type='Point',style={'fill':[0,0,0,0],'stroke':[0,0,0,0],'point':[1,0,0,1],'width':0,'radius':4})
    shared.query("""
CREATE TABLE map_tile_test.tegola_group_polygons(geom geometry(Polygon,3857) NOT NULL);
CREATE TABLE map_tile_test.tegola_group_points(geom geometry(Point,3857) NOT NULL);
CREATE TABLE map_tile_test.tegola_group_empty(geom geometry(Point,3857) NOT NULL);
INSERT INTO map_tile_test.tegola_group_polygons SELECT ST_Expand(ST_Centroid(ST_TileEnvelope(14,x,5000)),200)::geometry(Polygon,3857) FROM (VALUES (5000),(5001)) AS v(x);
INSERT INTO map_tile_test.tegola_group_points SELECT ST_Centroid(ST_TileEnvelope(14,x,5000))::geometry(Point,3857) FROM (VALUES (5000),(5001)) AS v(x);
CREATE INDEX ON map_tile_test.tegola_group_polygons USING gist(geom);
CREATE INDEX ON map_tile_test.tegola_group_points USING gist(geom);
CREATE INDEX ON map_tile_test.tegola_group_empty USING gist(geom);
GRANT SELECT ON map_tile_test.tegola_group_polygons,map_tile_test.tegola_group_points,map_tile_test.tegola_group_empty TO map_reader;
""")
    spec={'project':'group-fixture','source_id':'readonly','data_revision':'group-shards-v1','layers':[dict(base,id='park'),dict(points,id='poi'),dict(points,id='empty',table='tegola_group_empty')]}
    with tempfile.TemporaryDirectory() as td:
        root=pathlib.Path(td);cache=root/'cache';cache.mkdir(mode=0o700);ipc=root/'ipc';ipc.mkdir(mode=0o700)
        exp,meta=shared.export(root/'generation',spec,f'http://127.0.0.1:{shared.port()}')
        old=meta['map'];meta['source_manifest']['cache_layout']='group_shards_v1'
        canonical=json.dumps(meta['source_manifest'],ensure_ascii=False,sort_keys=True,separators=(',',':')).replace('\u2028','\\u2028').replace('\u2029','\\u2029').encode()
        meta['map']='rms_'+hashlib.sha256(canonical).hexdigest()[:24]
        (exp/'export.json').write_text(json.dumps(meta))
        toml=(exp/'tegola.toml').read_text();assert old in toml;(exp/'tegola.toml').write_text(toml.replace(old,meta['map']))
        env=os.environ.copy()
        with shared.generator(ipc,exp,cache,'group-shards') as sock:
            env.update(RUSTMAP_GROUP_EXPECT_COLD='1',RUSTMAP_GROUP_MANIFEST=str(exp/'export.json'),RUSTMAP_GROUP_CACHE=str(cache),RUSTMAP_GROUP_SOCKET=str(sock),RUSTMAP_GROUP_OUTPUT=str(OUT/'cold'))
            before=shared.count();subprocess.run(['cargo','test','--locked','--test','tegola_group_shards','--','--nocapture'],cwd=ROOT,env=env,check=True)
            after=shared.count();assert after-before==2,(before,after)
            names=['l_7061726b','l_706f69','l_656d707479'];keys=[]
            for name in names:
                key=f"{meta['map']}/{name}/14/5000/5000";file=cache/key
                p=json.loads(pathlib.Path(str(file)+'.rms-proof.json').read_text());raw=file.read_bytes()
                assert p['sha256']==hashlib.sha256(raw).hexdigest() and p['key']==key and raw==(OUT/'cold'/f'{name}.pbf.gz').read_bytes()
                keys.append({'key':key,'bytes':len(raw),'sha256':p['sha256']})
            assert not (cache/meta['map']/'14/5000/5000').exists()
            before=shared.count();cross_process(env,root/'cross-barrier');cross_after=shared.count();assert cross_after-before==2,(before,cross_after)
            for name in names:assert (cache/meta['map']/name/'14/5001/5000.rms-proof.json').is_file()
            assert not (cache/meta['map']/'14/5001/5000').exists()
        env.pop('RUSTMAP_GROUP_EXPECT_COLD',None)
        env['RUSTMAP_GROUP_OUTPUT']=str(OUT/'warm')
        before=shared.count();subprocess.run(['cargo','test','--locked','--test','tegola_group_shards','--','--nocapture'],cwd=ROOT,env=env,check=True)
        assert shared.count()==before
        cross_process(env,root/'cross-barrier');assert shared.count()==before
        for path in (OUT/'cold').iterdir():assert path.read_bytes()==(OUT/'warm'/path.name).read_bytes(),path.name
        print('TEGOLA_GROUP_ACTUAL_COLD2_WARM0',json.dumps(keys),flush=True)
        print('TEGOLA_GROUP_CROSS_PROCESS_COLD2_WARM0',flush=True)
        (OUT/'group-cache-evidence.json').write_text(json.dumps({'cold_queries':2,'warm_queries':0,'physical_keys':keys},indent=2))
if __name__=='__main__':run()
