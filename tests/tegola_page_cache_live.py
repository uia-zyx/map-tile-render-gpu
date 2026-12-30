#!/usr/bin/env python3
"""Actual complete-feature parent paging: one cold PostGIS source query,
bounded selected child pages, exact independent PNG, offline restart, no
ordinary aggregate cache or SQL fallback."""
import hashlib,json,os,pathlib,subprocess,tempfile
import tegola_shared_live as shared
ROOT,OUT=shared.ROOT,shared.OUT

def run():
    fixture=(ROOT/'tests/fixtures/tegola-original-page.sql').read_text()
    source=fixture[:fixture.index("SELECT 'ORACLE|")].replace('CREATE TEMP TABLE source_fixture','CREATE TABLE map_tile_test.page_source').replace('INSERT INTO source_fixture','INSERT INTO map_tile_test.page_source')
    shared.query(source+"""
CREATE INDEX ON map_tile_test.page_source USING gist(geom);
CREATE TABLE map_tile_test.page_marker(geom geometry(Point,3857) NOT NULL);
INSERT INTO map_tile_test.page_marker SELECT ST_Centroid(ST_TileEnvelope(14,5000,5000));
GRANT SELECT ON map_tile_test.page_source,map_tile_test.page_marker TO map_reader;
""")
    # Same exact proven page SQL, bound XYZ and private source selection.
    sql=fixture[fixture.index('WITH bounds AS MATERIALIZED'):fixture.index('SELECT \'PAGE|')]
    sql=sql.replace('ST_TileEnvelope(14,5000,5000)','ST_TileEnvelope($1,$2,$3)').replace('FROM source_fixture t','FROM map_tile_test.page_source t')
    # Page result uses the provider group name and one row per page.
    base={'schema':'map_tile_test','table':'page_marker','geometry':'geom','geometry_type':'Point','srid':3857,'fields':{},'filters':[],'style':{'fill':[0,0,0,0],'stroke':[0,0,0,0],'point':[1,0,0,1],'width':0,'radius':4}}
    spec={'project':'page-fixture','source_id':'readonly','data_revision':'complete-pages-v1','layers':[dict(base,id='original')]}
    with tempfile.TemporaryDirectory() as td:
        root=pathlib.Path(td);cache=root/'cache';cache.mkdir(mode=0o700);ipc=root/'ipc';ipc.mkdir(mode=0o700)
        exp,meta=shared.export(root/'generation',spec,f'http://127.0.0.1:{shared.port()}')
        old=meta['map'];src=meta['source_manifest'];src['cache_layout']='group_shards_v1';src['consumer_limits']['decoded_layer_bytes']=33554432
        layer=src['layers'][0];group=layer['name']
        sql=sql.replace("'l_aa'","$4::text")
        sql+="SELECT m.page::bigint,p.features::bigint,p.wkb_bytes::bigint,ST_XMin(p.bbox),ST_YMin(p.bbox),ST_XMax(p.bbox),ST_YMax(p.bbox),CASE WHEN octet_length(m.pbf)<=8388608 THEN m.pbf ELSE NULL END FROM page_mvt m JOIN page_bounds p USING(page) ORDER BY page"
        layer.update(fields={'__rms_full_geometry':'String','category':'String','rank':'Number'},native_original_wkb_encoding='rmsw1',original_geometry_type='LineString',native_original_wkb_max_bytes=1048576,native_original_page_profile='rms-pages-v1',native_original_page_sql=sql)
        canonical=json.dumps(src,ensure_ascii=False,sort_keys=True,separators=(',',':')).replace('\u2028','\\u2028').replace('\u2029','\\u2029').encode()
        meta['map']='rms_'+hashlib.sha256(canonical).hexdigest()[:24];(exp/'export.json').write_text(json.dumps(meta))
        toml=(exp/'tegola.toml').read_text();assert old in toml;(exp/'tegola.toml').write_text(toml.replace(old,meta['map']))
        env=dict(os.environ,RUSTMAP_PAGE_MANIFEST=str(exp/'export.json'),RUSTMAP_PAGE_CACHE=str(cache),RUSTMAP_PAGE_GROUP=group)
        with shared.generator(ipc,exp,cache,'complete-pages') as sock:
            env.update(RUSTMAP_PAGE_SOCKET=str(sock),RUSTMAP_PAGE_COLD='1')
            before=shared.count();subprocess.run(['cargo','test','--locked','--test','tegola_page_cache','--','--nocapture'],cwd=ROOT,env=env,check=True)
            after=shared.count();assert after-before==1,(before,after)
            receipt=cache/meta['map']/group/'14'/'5000'/'5000.rms-pages.json';proof=json.loads(receipt.read_text())
            assert proof['format']=='rms-tegola-complete-pages-v1' and len(proof['pages'])==61 and sum(d['features'] for d in proof['pages'])==2001
            assert len(proof['budgets'])==61 and sum(d['wkb_bytes'] for d in proof['pages'])==6770025
            assert not (cache/meta['map']/group/'14'/'5000'/'5000').exists()
            for page,budget in zip(proof['pages'],proof['budgets']):
                path=cache/meta['map']/f"{group}_p_{page['id']:08x}"/'14'/'5000'/'5000';data=path.read_bytes()
                assert len(data)==page['bytes'] and hashlib.sha256(data).hexdigest()==page['sha256'] and budget['id']==page['id']
            (OUT/'complete-parent-receipt.json').write_text(json.dumps(proof,indent=2))
        env['RUSTMAP_PAGE_COLD']='0'
        before=shared.count();subprocess.run(['cargo','test','--locked','--test','tegola_page_cache','--','--nocapture'],cwd=ROOT,env=env,check=True)
        assert shared.count()==before
        print('TEGOLA_COMPLETE_PAGE_CACHE_PASS cold_source_queries=1 warm_restart=0 pages=61 complete_features=2001 exact_child_rgba')
if __name__=='__main__':run()
