#!/usr/bin/env python3
"""Actual PostGIS ordered segment measures -> Tegola PBF -> strict native
measure proof -> native PNG. No browser/label/lossless claim."""
import pathlib,os,sys,subprocess,tempfile,json,hashlib
import tegola_shared_live as shared
ROOT,OUT=shared.ROOT,shared.OUT
def canonical(v):
    return json.dumps(v,ensure_ascii=False,sort_keys=True,separators=(',',':')).replace('\u2028','\\u2028').replace('\u2029','\\u2029').encode()
def quote(s):return json.dumps(s,ensure_ascii=False)
def run():
    paths=[[[-180,24],[-75,129],[460,129],[460,129],[460,45],[12,45],[400,129],[12,129],[400,129],[520,249]],[[-420,218],[640,218]]]
    vals=[]
    for part,points in enumerate(paths):
        vals.extend(f"({part},{order},{x},{y})" for order,(x,y) in enumerate(points))
    shared.query(f'''
CREATE TABLE map_tile_test.measured_paths(id text PRIMARY KEY,name text NOT NULL,geom geometry(LineString,3857) NOT NULL);
WITH p(part,ord,x,y) AS(VALUES {','.join(vals)}),
box AS(SELECT ST_TileEnvelope(22,1280255,1280128) e),
points AS(SELECT p.*,ST_SetSRID(ST_MakePoint(ST_XMin(e)+x*(ST_XMax(e)-ST_XMin(e))/256.0,ST_YMax(e)-y*(ST_YMax(e)-ST_YMin(e))/256.0),3857) pt FROM p CROSS JOIN box)
INSERT INTO map_tile_test.measured_paths
SELECT part::text,'measure fixture '||part,ST_MakeLine(pt ORDER BY ord) FROM points GROUP BY part;
CREATE INDEX ON map_tile_test.measured_paths USING gist(geom);
GRANT SELECT ON map_tile_test.measured_paths TO map_reader;
''')
    oracle=OUT/'measure-original.geojson'
    oracle.write_text(shared.query("""SELECT json_build_object('type','FeatureCollection','features',json_agg(json_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(geom,4326),15)::json,'properties','{}'::json) ORDER BY id)) FROM map_tile_test.measured_paths"""))
    with tempfile.TemporaryDirectory() as td:
        root=pathlib.Path(td);cache=root/'cache';cache.mkdir(mode=0o700);ipc=root/'ipc';ipc.mkdir(mode=0o700)
        sql_file=root/'measure.sql';env=os.environ.copy();env['RUSTMAP_TEGOLA_MEASURE_SQL']=str(sql_file)
        subprocess.run(['cargo','test','--locked','--test','tegola_line_measure','emit_measured_producer_sql','--','--nocapture'],cwd=ROOT,env=env,check=True)
        measured_sql=sql_file.read_text()
        # Independently validate the exact SQL against actual read-only DB
        # through Tegola's own provider below; this is only config assembly.
        spec={'project':'measure-fixture','source_id':'readonly','data_revision':'ordered-measure-compact-v1','layers':[{'id':'paths','schema':'map_tile_test','table':'measured_paths','geometry':'geom','geometry_type':'LineString','srid':3857,'fields':{'name':'String'},'filters':[],'style':{'fill':[0,0,0,0],'stroke':[.1,.2,.8,1],'point':[0,0,0,0],'width':3,'radius':0}}]}
        d=root/'generation';d.mkdir();manifest=d/'manifest.json';manifest.write_text(json.dumps(spec));exp=d/'export'
        subprocess.run([sys.executable,str(ROOT/'tools/export_tegola.py'),str(manifest),str(exp),'--base-url',f'http://127.0.0.1:{shared.port()}','--cache-maxzoom','22'],check=True)
        meta=json.loads((exp/'export.json').read_text());source=meta['source_manifest'];layer=source['layers'][0];old_sql=layer['sql'];old_map=meta['map']
        layer['sql']=measured_sql;layer['fields']['__rms_line_measure']='String';layer['native_line_measures']=True;layer['native_line_measure_encoding']='rmsm1'
        meta['map']='rms_'+hashlib.sha256(canonical(source)).hexdigest()[:24]
        toml=(exp/'tegola.toml').read_text()
        assert quote(old_sql) in toml and old_map in toml
        (exp/'tegola.toml').write_text(toml.replace(quote(old_sql),quote(measured_sql)).replace(old_map,meta['map']))
        (exp/'export.json').write_text(json.dumps(meta))
        os.environ['TEGOLA_TEST_PG_URI'] += '&options=-c%20jit%3Doff'
        with shared.generator(ipc,exp,cache,'measured') as sock:
            env.update(RUSTMAP_TEGOLA_MEASURE_MANIFEST=str(exp/'export.json'),RUSTMAP_TEGOLA_MEASURE_CACHE=str(cache),RUSTMAP_TEGOLA_MEASURE_SOCKET=str(sock),RUSTMAP_TEGOLA_MEASURE_ORACLE=str(oracle),RUSTMAP_TEGOLA_MEASURE_OUT=str(OUT/'cold'))
            before=shared.count();subprocess.run(['cargo','test','--locked','--test','tegola_line_measure','actual_tegola_measured_roundtrip','--','--nocapture'],cwd=ROOT,env=env,check=True)
            after=shared.count();assert after-before==2,(before,after)
            for x in (1280255,1280256):
                raw=(cache/meta['map']/'22'/str(x)/'1280128').read_bytes();assert raw==(OUT/'cold'/f'{x}.pbf.gz').read_bytes()
        env['RUSTMAP_TEGOLA_MEASURE_OUT']=str(OUT/'warm')
        before=shared.count();subprocess.run(['cargo','test','--locked','--test','tegola_line_measure','actual_tegola_measured_roundtrip','--','--nocapture'],cwd=ROOT,env=env,check=True)
        assert shared.count()==before
        for x in (1280255,1280256):
            for suffix in ('pbf.gz','png'):assert (OUT/'cold'/f'{x}.{suffix}').read_bytes()==(OUT/'warm'/f'{x}.{suffix}').read_bytes()
        print('TEGOLA_MEASURE_ACTUAL_COLD2_WARM0 same exact bytes and native PNG',flush=True)
if __name__=='__main__':run()
