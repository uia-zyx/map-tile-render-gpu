#!/usr/bin/env python3
"""Real managed PostGIS -> private full-original Tegola groups -> native rich PNG.
Independent oracle reads full original PostGIS geometry as GeoJSON; no MVT snapping,
clipping or reuse of the production decoder. Adjacent z22 children share one z14
source key. Native labels/curves/dashes/generalization are preserved by full geometry.
"""
import io,json,math,os,pathlib,re,subprocess,tempfile,time,urllib.request
from urllib.parse import urlencode
from PIL import Image
from tegola_compiler_server_live import ROOT,SERVER,GO,CONTAINER,OUT,port,call,js,process
ORIGIN=20037508.342789244
Z=22; X=1280130; Y=1280128; SCALE=2*ORIGIN/(2**Z)/256
def merc(px,py):return (-ORIGIN+(X*256+px)*SCALE,ORIGIN-(Y*256+py)*SCALE)
def wkt(typ,coords):
    ring=lambda rr:','.join(f'{x:.12f} {y:.12f}' for x,y in map(lambda p:merc(*p),rr))
    return 'POLYGON('+','.join('('+ring(rr)+')' for rr in coords)+')' if typ=='Polygon' else 'LINESTRING('+ring(coords)+')'
def sql(s):
    return subprocess.check_output(['docker','exec','-i',CONTAINER,'psql','-XAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','map_test'],input=s,text=True).strip()
def q(value):return "'"+value.replace("'","''")+"'"
def counts():
    return tuple(map(int,sql("""SELECT coalesce(sum(calls) FILTER (WHERE query ILIKE '%ST_AsMVT(%'),0),coalesce(sum(calls) FILTER (WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT ILIKE '%ST_AsMVT%'),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query NOT ILIKE '%pg_stat_statements%';""").split('|')))
def picture(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
def run():
    generation=os.environ['MAP_POSTGIS_FINAL_STATIC_GENERATION']
    assert re.fullmatch('[0-9a-f]{16}',generation)
    schema='map_region_'+generation
    rows=[
      ('river','original-line','river','LineString',[(-170,80),(60,110),(160,130),(225,105),(300,90),(400,120),(550,130),(750,100)],'Blue River'),
      ('road','original-line','road','LineString',[(-120,208),(140,206),(250,212),(350,208),(620,212)],'Old road'),
      ('park','original-area','park','Polygon',[[(65,10),(360,10),(360,65),(265,65),(265,175),(65,175),(65,10)],[(100,45),(100,70),(145,70),(145,45),(100,45)]],'Green park'),
      ('island','original-area','park','Polygon',[[(380,150),(475,150),(475,245),(380,245),(380,150)]],'Island'),
    ]
    inserts=[]
    for id,kind,category,typ,coords,name in rows:
        table='planet_osm_line' if typ=='LineString' else 'planet_osm_polygon'
        inserts.append(f"INSERT INTO {schema}.{table}(id,name,kind,category,tags,label_priority,overview,way) VALUES ({q('original-oracle-'+id)},{q(name)},{q(kind)},{q(category)},'{{}}'::jsonb,80,'no',ST_Multi(ST_GeomFromText({q(wkt(typ,coords))},3857)));")
    cleanup=f"DELETE FROM {schema}.planet_osm_line WHERE id LIKE 'original-oracle-%'; DELETE FROM {schema}.planet_osm_polygon WHERE id LIKE 'original-oracle-%';"
    sql(cleanup+''.join(inserts))
    try:
      with tempfile.TemporaryDirectory() as td:
        root=pathlib.Path(td)
        for k in ('projects','export','cache','ipc'):(root/k).mkdir(mode=0o700)
        conf=root/'config.json'
        conf.write_text(json.dumps({'renderer':'cpu','layers':[],
           'catalog':{'sources':[{'id':'regional','title':'Managed fixture','dsn_env':'MAP_REGION_DSN','tables':[
             {'id':'lines','schema':schema,'table':'planet_osm_line','geometry_column':'way'},
             {'id':'areas','schema':schema,'table':'planet_osm_polygon','geometry_column':'way'}]}]}}))
        # Normalize a real SVG through the renderer's public asset importer.
        patterns=root/'patterns';patterns.mkdir(mode=0o700)
        assetport=port();assetbase=f'http://127.0.0.1:{assetport}'
        assetenv=os.environ.copy();assetenv.update(MAP_CONFIG=str(conf),MAP_BIND=f'127.0.0.1:{assetport}',MAP_PATTERNS_DIR=str(patterns),MAP_PROJECTS_DIR=str(root/'projects'),MAP_DISK_TILE_CACHE_MODE='off')
        svg=b'<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><path d="M8 1 L15 14 H1 Z" fill="#164c28"/></svg>'
        with process(SERVER,[],assetenv,root/'asset-import.log','asset-import',health=assetbase+'/healthz'):
            request=urllib.request.Request(assetbase+'/patterns',data=svg,method='POST',headers={'Content-Type':'image/svg+xml'})
            with urllib.request.urlopen(request,timeout=30) as reply: asset=json.load(reply)['asset_id']
        assert re.fullmatch('[a-f0-9]{64}',asset)
        label={'field':'name','size':14,'color':[0.05,0.05,0.05,1],'halo':[1,1,1,1],'halo_width':1.5,'min_zoom':18,'max_zoom':22,'priority_field':'label_priority','font_family':'liberation_sans'}
        blank={'fill':[0,0,0,0],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0,'generalize':False}
        area={**blank,'fill':[0.65,0.84,0.6,1],'stroke':[0.15,0.35,0.12,1],'width':1,'label':{**label,'placement':'polygon'},'pattern':{'asset_id':asset,'size':16,'gap':9,'angle':0,'opacity':0.68}}
        line={**blank,'stroke':[0.1,0.3,0.8,1],'width':4,'generalize':True,'generalization':{'max_zoom':22,'line_tolerance_px':0.5,'min_polygon_bbox_px2':0,'min_line_extent_px':1.0,'point_cell_px':0,'polygon_tolerance_px':0,'aggregate_buildings':False},'label':{**label,'placement':'line','line_layout':'follow_curve','max_turn_deg':45,'repeat_distance':180}}
        road={**line,'stroke':[0.5,0.2,0.05,1],'label':{**label,'placement':'line','repeat_distance':200}}
        eq=lambda field,value:{'op':'eq','column':field,'value':value}
        pred=lambda category:{'op':'and','children':[eq('kind','original-line'),eq('category',category)]}
        leaves=[
          {'kind':'layer','id':'area','title':'Area','source_id':'areas','filter':eq('kind','original-area'),'style':area,'min_zoom':14,'max_zoom':22},
          {'kind':'layer','id':'river','title':'River','source_id':'lines','filter':pred('river'),'style':line,'min_zoom':14,'max_zoom':22},
          {'kind':'layer','id':'road','title':'Road','source_id':'lines','filter':pred('road'),'style':road,'min_zoom':14,'max_zoom':22}]
        draft={'title':'Original source rich map','sources':[{'kind':'catalog','id':'areas','source_id':'regional','table_id':'areas'},{'kind':'catalog','id':'lines','source_id':'regional','table_id':'lines'}],'nodes':leaves}
        oracle=[]
        for leaf in leaves:
            id=leaf['id'];table='planet_osm_polygon' if id=='area' else 'planet_osm_line'
            cond="kind='original-area'" if id=='area' else "kind='original-line' AND category="+q(id)
            data=sql(f"""SELECT json_build_object('type','FeatureCollection','features',coalesce(json_agg(json_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(way,4326),15)::json,'properties',json_build_object('name',name,'label_priority',label_priority)) ORDER BY ST_XMin(Box3D(way)),ST_YMin(Box3D(way)),id),'[]'::json)) FROM {schema}.{table} WHERE {cond};""")
            path=root/f'{id}.geojson';path.write_text(data)
            oracle.append({'id':id,'title':id,'kind':'geojson','path':str(path),'style':leaf['style'],'min_zoom':14,'max_zoom':22})
        original=root/'original.json';original.write_text(json.dumps({'renderer':'cpu','layers':oracle}))
        p=port();base=f'http://127.0.0.1:{p}';pp='/api/projects/tegola-original-rich'
        qport=port();other=f'http://127.0.0.1:{qport}'
        pointer=root/'managed-active';pointer.write_text(generation)
        env=os.environ.copy();env.update(MAP_PATTERNS_DIR=str(patterns),MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_CONFIG=str(conf),MAP_BIND=f'127.0.0.1:{p}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),MAP_TEGOLA_IPC_BINARY=str(GO),MAP_TEGOLA_ACTIVATION='1',MAP_MVT_ENABLE='1',MAP_DISK_TILE_CACHE_MODE='off',MAP_MBTILES_EXPORT_RESERVE_BYTES=str(64*1024**2))
        oracle_env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')};oracle_env.update(MAP_PATTERNS_DIR=str(patterns),MAP_CONFIG=str(original),MAP_BIND=f'127.0.0.1:{qport}',MAP_RENDERER='cpu',MAP_DISK_TILE_CACHE_MODE='off')
        def render(host,prefix,x,layers='area,river,road'):
            path=prefix+f'/composite/{Z}/{x}/{Y}.png?'+urlencode({'layers':layers,'renderer':'cpu','priorities':','.join(map(str,range(len(layers.split(',')))))})
            status,data=call(host,'GET',path);assert status==200,(path,status,data[:500]);return data
        def compare(x):
            native=render(base,pp,x);legacy=render(other,'',x)
            a,b=picture(native),picture(legacy)
            assert a.getchannel('A').getbbox() and a.tobytes()==b.tobytes(),(x,sum(v!=w for v,w in zip(a.tobytes(),b.tobytes())))
            return native
        with process(SERVER,[],oracle_env,root/'original-reference.log','original-reference',health=other+'/healthz'):
          with process(SERVER,[],env,root/'original-cold.log','original-cold',health=base+'/healthz'):
            js(base,'POST',pp,{'title':draft['title'],'clone_configured':False})
            # Project assets are isolated: upload the same source SVG into
            # this project's own store, then assert content identity matches
            # the independent oracle's separately normalized global asset.
            request=urllib.request.Request(base+pp+'/patterns',data=svg,method='POST',headers={'Content-Type':'image/svg+xml'})
            with urllib.request.urlopen(request,timeout=30) as reply: project_asset=json.load(reply)['asset_id']
            assert project_asset==asset
            saved=js(base,'PUT',pp,draft);rev=saved['revision']
            plan=js(base,'POST',pp+'/tegola/prepare',{'revision':rev,'cache_maxzoom':14})
            assert plan['compile_ready'] and not plan['maplibre_style_compatible'],plan
            mid=plan['map'];bundle=root/'export'/'tegola-original-rich'/mid
            manifest=json.loads((bundle/'export.json').read_text());groups=manifest['source_manifest']['layers']
            assert len(groups)==2 and all(g['geometry_type']=='Point' and g['native_original_wkb_encoding']=='rmsw1' and '__rms_full_geometry' in g['fields'] for g in groups),groups
            assert {g['original_geometry_type'] for g in groups}=={'MultiLineString','MultiPolygon'}
            adaptive=env.get('MAP_TEGOLA_ADAPTIVE_XYZ','1')=='1'
            for g in groups:assert g['native_original_page_sql'].startswith('/*rms_go_spatial_xyz_hybrid_v1*/')==(adaptive and 'source_zoom_policy' not in g)
            before=counts();t0=time.monotonic();act=js(base,'POST',pp+'/tegola/activate',{'revision':rev,'cache_maxzoom':14,'probe':[Z,X,Y],'allow_quantized_preview':True});cold_ms=(time.monotonic()-t0)*1000
            assert act['active'] and counts()==(before[0]+1,before[1]),(before,counts(),act)
            first=compare(X);second=compare(X+1);assert counts()==(before[0]+1,before[1]),(before,counts())
            for g in groups:
                path=root/'cache'/mid/g['name']/'14'/str(X>>8)/str(Y>>8)
                assert path.is_file() and path.with_name(path.name+'.rms-proof.json').is_file(),path
            assert not (root/'cache'/mid/'14'/str(X>>8)/str(Y>>8)).exists()
            assert not list((root/'cache'/mid).rglob('*.rms-pages.json')),'combined ordinary batch duplicated as pages'
            t0=time.monotonic();single=render(base,pp,X,'road');single_ms=(time.monotonic()-t0)*1000
            assert picture(single).tobytes()==picture(render(other,'',X,'road')).tobytes() and counts()==(before[0]+1,before[1])
            assert not list((root/'cache'/mid).rglob('*.rms-pages.json')),'layer-only read duplicated existing ordinary batch'
            # A proof header is only a routing hint; corrupted identity must
            # fail closed without acquiring another representation or SQL.
            line_group=next(g for g in groups if g['original_geometry_type']=='MultiLineString')
            proof=root/'cache'/mid/line_group['name']/'14'/str(X>>8)/(str(Y>>8)+'.rms-proof.json');original_proof=proof.read_bytes();bad_proof=json.loads(original_proof);bad_proof['key']='invalid-proof-key';proof.write_text(json.dumps(bad_proof))
            try:
                status,_=call(base,'GET',pp+f'/composite/{Z}/{X+2}/{Y}.png?'+urlencode({'layers':'road','renderer':'cpu','priorities':'0'}));assert status in (409,422,503) and counts()==(before[0]+1,before[1]),(status,counts())
                assert not list((root/'cache'/mid).rglob('*.rms-pages.json')),'corrupt proof triggered duplicate pages'
            finally:proof.write_bytes(original_proof)
            assert picture(render(base,pp,X+2,'road')).tobytes()==picture(render(other,'',X+2,'road')).tobytes() and counts()==(before[0]+1,before[1])
            print('TEGOLA_ORIGINAL_MULTI_GROUP_BATCH',json.dumps({'adaptive_compiler':adaptive,'cold_ms':round(cold_ms,3),'single_warm_ms':round(single_ms,3),'sql_cold':1,'sql_warm':0,'ordinary_groups':len(groups),'paged_groups':0,'corrupt_proof_failed_closed':True}),flush=True)
            # Full original packet data is private even if the request targets
            # its actual physical XYZ. Never expose a misleading Point PBF.
            st,raw=call(base,'GET',pp+f'/tegola/tiles/14/{X>>8}/{Y>>8}.pbf?'+urlencode({'map':mid,'rev':rev}))
            assert st==400 and counts()==(before[0]+1,before[1]),(st,raw[:500],counts())
            # The operator's approximate browser view must encode standard
            # geometry, keep the same verified source and never expose packets.
            from urllib.parse import unquote
            preview_query=urlencode({'map':mid,'rev':rev,'preview':'true'})
            status,doc=call(base,'GET',pp+'/tegola/style.json?'+preview_query)
            assert status==200,(status,doc[:500]);doc=json.loads(doc)
            assert doc['metadata']['rustmap:limitations']
            assert any(l['type']=='symbol' and l['layout']['text-field'] for l in doc['layers']),doc
            assert 'Point' not in doc['metadata']['rustmap:profile']
            tilejson=json.loads(unquote(doc['sources']['map-data']['url'].split(',',1)[1]))
            assert tilejson['tileSize']==256 and tilejson['maxzoom']==14 and 'preview=true' in tilejson['tiles'][0]
            assert all(not any(k.startswith('__rms_') and k!='__rms_members' for k in l['fields']) for l in tilejson['vector_layers'])
            status,raw=call(base,'GET',pp+f'/tegola/tiles/14/{X>>8}/{Y>>8}.pbf?'+preview_query)
            import gzip
            assert status==200,(status,raw[:500])
            raw=gzip.decompress(raw) if raw.startswith(b'\x1f\x8b') else raw
            assert b'__rms_full_geometry' not in raw and b'Blue River' in raw and b'Green park' in raw,(len(raw),counts())
            assert counts()==(before[0]+1,before[1]),counts()
            # Source groups are private WKB packet transport, but an explicit
            # standard export must convert them to real clipped lines/polygons.
            import sqlite3,time,gzip
            x,y=X>>8,Y>>8
            lon=lambda k:k/2**14*360-180
            lat=lambda k:math.degrees(math.atan(math.sinh(math.pi*(1-2*k/2**14))))
            archive_request={"revision":rev,"bounds":[lon(x+.01),lat(y+.99),lon(x+.99),lat(y+.01)],"minzoom":14,"maxzoom":14,"max_bytes":64*1024**2}
            endpoint=pp+'/mbtiles/export'
            portable=js(base,'POST',endpoint+'/plan',archive_request)
            assert portable['total']==1 and len(portable['profile']['converted_original_groups'])==2 and not portable['profile']['omitted_layers']
            job=js(base,'POST',endpoint,archive_request)
            for _ in range(150):
                exported=js(base,'GET',endpoint)
                if exported['state'] not in ('running','publishing'):break
                time.sleep(.2)
            assert exported['state']=='complete',exported
            archive=root/'projects'/'.mbtiles-exports'/'tegola-original-rich'/job['id']/'map.mbtiles'
            with sqlite3.connect(archive.as_uri()+'?mode=ro',uri=True) as db:
                metadata=dict(db.execute('SELECT name,value FROM metadata'))
                layers=json.loads(metadata['json'])['vector_layers']
                blob=db.execute('SELECT tile_data FROM tiles WHERE zoom_level=14 AND tile_column=? AND tile_row=?',(x,2**14-1-y)).fetchone()[0]
                assert b'__rms_full_geometry' not in gzip.decompress(blob)
            # Existing independent fixture decoder verifies real source kinds
            # rather than the synthetic Point packet encoding.
            kinds=set()
            for group in layers:
                assert '__rms_full_geometry' not in group['fields']
                proc=subprocess.run(['python3','-I',str(ROOT/'src/server/api/vector_mbtiles.py'),'tile',str(archive),group['id'],json.dumps(list(group['fields'])),str(14),str(x),str(y)],capture_output=True,check=True)
                kinds.update(f['geometry']['type'] for f in json.loads(proc.stdout)['features'])
            assert kinds & {'Polygon','MultiPolygon'} and kinds & {'LineString','MultiLineString'} and 'Point' not in kinds,kinds
            assert counts()==(before[0]+1,before[1]),(before,counts())
            print('TEGOLA_ORIGINAL_MBTILES_PASS standard actual line/polygon geometry from private native original cache; no extra SQL',flush=True)
            assert compare(X)==first and compare(X+1)==second and counts()==(before[0]+1,before[1])
            OUT.mkdir(parents=True,exist_ok=True);picture(first).save(OUT/'original-rich-left.png');picture(second).save(OUT/'original-rich-right.png')
          with process(SERVER,[],env,root/'original-warm.log','original-warm',health=base+'/healthz'):
            assert compare(X)==first and compare(X+1)==second and counts()==(before[0]+1,before[1]),(before,counts())
        print('TEGOLA_ORIGINAL_RICH_NATIVE_PASS full original polygon hole/label/SVG pattern, generalized curved line and source membership, adjacent z22 exact independent RGBA; one z14 MVT query, warm/restart SQL0, private PBF denied',flush=True)
    finally:sql(cleanup)
if __name__=='__main__':run()
