#!/usr/bin/env python3
"""Actual dense compiler page SQL: assert expensive MVT aggregate executes once.
Uses a disposable managed fixture, exact generated SQL and restricted map_reader.
The normal 10-second SQL deadline is retained; no row/cap reduction.
"""
import json,os,pathlib,re,tempfile
from tegola_compiler_server_live import SERVER,GO,OUT,port,js,process
from tegola_original_rich_live import sql
def run():
 generation=os.environ['MAP_POSTGIS_FINAL_STATIC_GENERATION'];assert re.fullmatch('[a-f0-9]{16}',generation)
 schema='map_region_'+generation
 cleanup=f"DELETE FROM {schema}.planet_osm_line WHERE id LIKE 'page-plan-fixture-%';"
 sql(cleanup+f"""WITH b AS (SELECT ST_TileEnvelope(11,1238,655) g), p AS (
 SELECT id,ST_SetSRID(ST_Point(ST_XMin(g)+(ST_XMax(g)-ST_XMin(g))*((id%150+.1+.6*i/19.)/150.),ST_YMin(g)+(ST_YMax(g)-ST_YMin(g))*((id/150+.5+.2*sin(id*17+i*.57))/140.)),3857) pt,i
 FROM b,generate_series(0,20423) id,generate_series(0,19) i)
 INSERT INTO {schema}.planet_osm_line(id,name,kind,category,tags,label_priority,overview,way)
 SELECT 'page-plan-fixture-'||id,CASE WHEN id%3=0 THEN 'Road '||id ELSE '' END,'page-plan-oracle','road','{{}}'::jsonb,id%9,'no',ST_Multi(ST_MakeLine(pt ORDER BY i)) FROM p GROUP BY id;
 ANALYZE {schema}.planet_osm_line;""")
 try:
  with tempfile.TemporaryDirectory() as td:
   root=pathlib.Path(td)
   for name in ('projects','export','cache','ipc'):(root/name).mkdir(mode=0o700)
   conf=root/'config.json'
   style={'fill':[0,0,0,0],'stroke':[.12,.25,.8,1],'width':2.8,'point':[0,0,0,0],'radius':0,'generalize':False,'label':{'field':'name','size':16,'color':[.1,.1,.15,1],'halo':[1,1,1,1],'halo_width':1.5,'placement':'line','line_layout':'follow_curve','max_turn_deg':45,'repeat_distance':180,'min_zoom':16,'max_zoom':22,'priority_field':'label_priority','font_family':'liberation_sans'}}
   conf.write_text(json.dumps({'renderer':'cpu','layers':[],'catalog':{'sources':[{'id':'regional','title':'Managed fixture','dsn_env':'MAP_REGION_DSN','tables':[{'id':'lines','schema':schema,'table':'planet_osm_line','geometry_column':'way'}]}]}}))
   p=port();base=f'http://127.0.0.1:{p}';prefix='/api/projects/page-plan-live'
   pointer=root/'managed-active';pointer.write_text(generation)
   env=os.environ.copy();env.update(MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_CONFIG=str(conf),MAP_BIND=f'127.0.0.1:{p}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),MAP_TEGOLA_IPC_BINARY=str(GO),MAP_TEGOLA_ACTIVATION='1',MAP_TEGOLA_ADAPTIVE_XYZ='0',MAP_MVT_ENABLE='1',MAP_DISK_TILE_CACHE_MODE='off')
   with process(SERVER,[],env,root/'page-plan.log','page-plan',health=base+'/healthz'):
    js(base,'POST',prefix,{'title':'Dense page compiler','clone_configured':False})
    draft={'title':'Dense page compiler','sources':[{'kind':'catalog','id':'lines','source_id':'regional','table_id':'lines'}],'nodes':[{'kind':'layer','id':'road','title':'Road','source_id':'lines','filter':{'op':'eq','column':'kind','value':'page-plan-oracle'},'style':style,'min_zoom':16,'max_zoom':22}]}
    saved=js(base,'PUT',prefix,draft);rev=saved['revision']
    plan=js(base,'POST',prefix+'/tegola/prepare',{'revision':rev,'cache_maxzoom':22});assert plan['compile_ready'],plan
    manifest=json.loads((root/'export'/'page-plan-live'/plan['map']/'export.json').read_text());g=manifest['source_manifest']['layers'][0]
    assert g['native_original_page_profile']=='rms-pages-v1'
    query=g['native_original_page_sql'];assert 'page_mvt AS MATERIALIZED' in query and 'page_bounds AS MATERIALIZED' in query
    result=sql("SET ROLE map_reader; SET client_min_messages=error; SET statement_timeout='10s'; SET jit=on; PREPARE page(int,int,int,text) AS "+query+"; EXPLAIN (ANALYZE,BUFFERS,COSTS OFF,FORMAT JSON) EXECUTE page(11,1238,655,'"+g['name']+"');")
    report=json.loads(result[result.index('['):])[0];nodes=[]
    def visit(node):
     nodes.append(node)
     for child in node.get('Plans',[]):visit(child)
    visit(report['Plan'])
    raw=[x for x in nodes if x.get('Subplan Name')=='CTE raw']
    mvt=[x for x in nodes if x.get('Subplan Name')=='CTE page_mvt']
    bounds=[x for x in nodes if x.get('Subplan Name')=='CTE page_bounds']
    assert len(raw)==len(mvt)==len(bounds)==1 and raw[0]['Actual Rows']==20424
    assert mvt[0]['Actual Loops']==bounds[0]['Actual Loops']==1 and 1<mvt[0]['Actual Rows']<=64,report
    assert report['Execution Time']<10000,report
    OUT.mkdir(parents=True,exist_ok=True);(OUT/'dense-compiled-page-plan.json').write_text(json.dumps(report,indent=2))
    # Real >1 MiB geometry in exactly the compiled page query. Previously
    # its complete page was poisoned with NULL despite a valid source feature.
    sql(f"""WITH b AS (SELECT ST_TileEnvelope(11,1238,655) g), p AS (
     SELECT i,ST_SetSRID(ST_Point(ST_XMin(g)+(ST_XMax(g)-ST_XMin(g))*(.2+.5*i/90000.),ST_YMin(g)+(ST_YMax(g)-ST_YMin(g))*(.3+.02*sin(i*.01))),3857) pt
     FROM b,generate_series(0,90000) i)
     INSERT INTO {schema}.planet_osm_line(id,name,kind,category,tags,label_priority,overview,way)
     SELECT 'page-plan-fixture-large','Long original','page-plan-oracle','road','{{}}'::jsonb,1,'no',ST_Multi(ST_MakeLine(pt ORDER BY i)) FROM p;""")
    # Use the same frozen SQL, same read-only role, no relaxed page budget.
    bound=query.replace('$1','11').replace('$2','1238').replace('$3','655').replace('$4',"'"+g['name']+"'")
    dense=sql("SET ROLE map_reader; SET client_min_messages=error; SET statement_timeout='10s'; WITH checked(page,features,wkb_bytes,minx,miny,maxx,maxy,pbf,largest_feature_wkb,oversize_features,missing_features) AS ("+bound+") SELECT sum(features),max(wkb_bytes),count(*) FILTER (WHERE pbf IS NULL OR octet_length(pbf)=0),sum(oversize_features+missing_features) FROM checked;")
    feature_count,largest,missing,invalid_features=map(int,dense.splitlines()[-1].split('|'))
    assert feature_count==20425 and 1048576<largest<=4*1024*1024 and missing==0 and invalid_features==0,dense
    print('TEGOLA_LARGE_COMPLETE_PAGE_PASS largest_page_wkb',largest,'complete_features',feature_count,flush=True)
    print('TEGOLA_PAGE_SQL_PLAN_PASS actual compiler 20424 complete lines, pages',mvt[0]['Actual Rows'],'MVT aggregate loops1, SQL ms',report['Execution Time'],flush=True)
 finally:sql(cleanup)
if __name__=='__main__':run()
