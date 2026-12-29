#!/usr/bin/env python3
"""Actual same-generation Tegola detail and coarser native overlay physical keys.

Independent original PostGIS geometry and real PostgreSQL query counts; no
substitute tile encoder, no alternate vector cache.
"""
import pathlib,os,sys,subprocess,tempfile,json,hashlib
import tegola_shared_live as shared
ROOT,OUT=shared.ROOT,shared.OUT

def canonical(v):
    return json.dumps(v,ensure_ascii=False,sort_keys=True,separators=(',',':')).replace('\u2028','\\u2028').replace('\u2029','\\u2029').encode()

def run():
    shared.query("""
CREATE TABLE map_tile_test.measured_long_paths(id text PRIMARY KEY,name text NOT NULL,geom geometry(LineString,3857) NOT NULL);
WITH p(ord,x,y) AS(VALUES (0,-1700.2,128.3),(1,2200.4,128.3)),
box AS(SELECT ST_TileEnvelope(22,1280255,1280128) e),
points AS(SELECT p.*,ST_SetSRID(ST_MakePoint(ST_XMin(e)+x*(ST_XMax(e)-ST_XMin(e))/256.0,ST_YMax(e)-y*(ST_YMax(e)-ST_YMin(e))/256.0),3857) pt FROM p CROSS JOIN box)
INSERT INTO map_tile_test.measured_long_paths SELECT 'long-river','Long river designation through east-west corridor',ST_MakeLine(pt ORDER BY ord) FROM points;
CREATE INDEX ON map_tile_test.measured_long_paths USING gist(geom);
GRANT SELECT ON map_tile_test.measured_long_paths TO map_reader;
""")
    oracle=OUT/'split-original.geojson'
    oracle.write_text(shared.query("""SELECT json_build_object('type','FeatureCollection','features',json_agg(json_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(geom,4326),15)::json,'properties',json_build_object('name',name)) ORDER BY id)) FROM map_tile_test.measured_long_paths"""))
    with tempfile.TemporaryDirectory() as td:
        root=pathlib.Path(td);cache=root/'cache';cache.mkdir(mode=0o700);ipc=root/'ipc';ipc.mkdir(mode=0o700)
        sql_file=root/'measure.sql';env=os.environ.copy();env['RUSTMAP_TEGOLA_MEASURE_SQL']=str(sql_file)
        subprocess.run(['cargo','test','--locked','--test','tegola_line_measure','emit_measured_producer_sql','--','--nocapture'],cwd=ROOT,env=env,check=True)
        measured_sql=sql_file.read_text()
        assert '"map_tile_test"."measured_paths"' in measured_sql
        measured_sql=measured_sql.replace('"map_tile_test"."measured_paths"','"map_tile_test"."measured_long_paths"')
        spec={'project':'split-measure-fixture','source_id':'readonly','data_revision':'ordered-measure-split-v1','layers':[{'id':'paths','schema':'map_tile_test','table':'measured_long_paths','geometry':'geom','geometry_type':'LineString','srid':3857,'fields':{'name':'String'},'filters':[],'style':{'fill':[0,0,0,0],'stroke':[.35,.2,.1,1],'point':[0,0,0,0],'width':3,'radius':0}}]}
        d=root/'generation';d.mkdir();manifest=d/'manifest.json';manifest.write_text(json.dumps(spec));exp=d/'export'
        subprocess.run([sys.executable,str(ROOT/'tools/export_tegola.py'),str(manifest),str(exp),'--base-url',f'http://127.0.0.1:{shared.port()}','--cache-maxzoom','22'],check=True)
        meta=json.loads((exp/'export.json').read_text());source=meta['source_manifest'];layer=source['layers'][0];old_sql=layer['sql'];old_map=meta['map']
        layer['sql']=measured_sql;layer['fields']['__rms_line_measure']='String';layer['native_line_measures']=True;layer['native_line_measure_encoding']='rmsm1'
        meta['map']='rms_'+hashlib.sha256(canonical(source)).hexdigest()[:24]
        toml=(exp/'tegola.toml').read_text();assert json.dumps(old_sql,ensure_ascii=False) in toml and old_map in toml
        (exp/'tegola.toml').write_text(toml.replace(json.dumps(old_sql,ensure_ascii=False),json.dumps(measured_sql,ensure_ascii=False)).replace(old_map,meta['map']))
        (exp/'export.json').write_text(json.dumps(meta))
        with shared.generator(ipc,exp,cache,'split-measured') as sock:
            env.update(RUSTMAP_TEGOLA_SPLIT_MANIFEST=str(exp/'export.json'),RUSTMAP_TEGOLA_SPLIT_CACHE=str(cache),RUSTMAP_TEGOLA_SPLIT_SOCKET=str(sock),RUSTMAP_TEGOLA_SPLIT_ORACLE=str(oracle),RUSTMAP_TEGOLA_SPLIT_OUT=str(OUT/'split-cold'))
            before=shared.count();subprocess.run(['cargo','test','--locked','--test','tegola_line_measure','actual_tegola_split_overlay_roundtrip','--','--nocapture'],cwd=ROOT,env=env,check=True)
            after=shared.count();assert after-before==4,(before,after)
            keys=[(22,1280255,1280128),(22,1280256,1280128),(17,40007,40004),(17,40008,40004)]
            evidence=[]
            for z,x,y in keys:
                key=f"{meta['map']}/{z}/{x}/{y}";file=cache/key;raw=file.read_bytes();p=json.loads(pathlib.Path(str(file)+'.rms-proof.json').read_text())
                sha=hashlib.sha256(raw).hexdigest()
                assert p['sha256']==sha and p['key']==key and raw==(OUT/'split-cold'/f'{z}-{x}-{y}.pbf.gz').read_bytes()
                evidence.append({'key':key,'bytes':len(raw),'sha256':sha})
        env['RUSTMAP_TEGOLA_SPLIT_OUT']=str(OUT/'split-warm')
        before=shared.count();subprocess.run(['cargo','test','--locked','--test','tegola_line_measure','actual_tegola_split_overlay_roundtrip','--','--nocapture'],cwd=ROOT,env=env,check=True)
        assert shared.count()==before
        for path in (OUT/'split-cold').iterdir():
            assert path.read_bytes()==(OUT/'split-warm'/path.name).read_bytes(),path.name
        print('TEGOLA_SPLIT_ACTUAL_COLD4_WARM0',json.dumps(evidence),flush=True)
        (OUT/'split-cache-evidence.json').write_text(json.dumps({'cold_queries':4,'warm_queries':0,'physical_keys':evidence},indent=2))
if __name__=='__main__':run()
