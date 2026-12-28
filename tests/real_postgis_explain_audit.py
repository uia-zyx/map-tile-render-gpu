"""Representative native BBOX/attribute queries with actual read-only plans.
This deliberately is not labelled the full renderer's materialized payload
query. Actual full SQL aggregate timings come from pg_stat_statements in the
HTTP profile. PostgreSQL planner/execution budget remains bounded.
"""
import json, math, re, subprocess, sys
from pathlib import Path
container,out,generation=sys.argv[1:];out=Path(out);assert re.fullmatch('[a-f0-9]{16}',generation);schema='map_region_'+generation

def pg(sql):
 return subprocess.check_output(['docker','exec','-i',container,'psql','-XqAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','regional'],input=sql,text=True,timeout=60).strip()
def bbox(z,lon=37.62,lat=54.19):
 n=2**z;x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)*n/2)
 o=20037508.342789244;s=2*o/n;return (-o+x*s,o-(y+1)*s,-o+(x+1)*s,o-y*s)
settings=pg("SELECT json_object_agg(name,setting||coalesce(' '||unit,'')) FROM pg_settings WHERE name IN ('server_version','shared_buffers','effective_cache_size','work_mem','random_page_cost','effective_io_concurrency','max_parallel_workers','max_parallel_workers_per_gather','fsync','full_page_writes','synchronous_commit','autovacuum','track_io_timing','pg_stat_statements.track_planning');")
counts=pg(f"SELECT json_build_object('generation','{generation}','db_bytes',pg_database_size(current_database()),'points',(SELECT count(*) FROM {schema}.planet_osm_point),'lines',(SELECT count(*) FROM {schema}.planet_osm_line),'polygons',(SELECT count(*) FROM {schema}.planet_osm_polygon));")
indexes=pg(f"SELECT json_agg(json_build_object('table',tablename,'index',indexname,'definition',indexdef)) FROM pg_indexes WHERE schemaname='{schema}';")
stats=pg(f"SELECT json_agg(json_build_object('table',relname,'estimated_live',n_live_tup,'last_analyze',last_analyze,'last_autoanalyze',last_autoanalyze,'seq_scan',seq_scan,'idx_scan',idx_scan)) FROM pg_stat_user_tables WHERE schemaname='{schema}';")
results={'settings':json.loads(settings),'dataset':json.loads(counts),'indexes':json.loads(indexes),'table_statistics':json.loads(stats),'representative_plans':[],'note':'Representative native source CRS 3857 BBOX and exact intersection with actual geometry and typed attributes; full renderer SQL aggregate measured separately. No new indexes.'}
for table,kind,z in [('polygon','water',8),('polygon','landuse',12),('polygon','building',16),('line','highway',14),('point','place',12)]:
 coords=','.join(str(v) for v in bbox(z));sql=f"""BEGIN READ ONLY; SET LOCAL ROLE region_reader; SET LOCAL statement_timeout='15s';
 EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) WITH search AS NOT MATERIALIZED (SELECT ST_MakeEnvelope({coords},3857) AS bounds)
 SELECT t.id,t.name,t.kind,t.category,ST_AsBinary(ST_Transform(t.way,4326)) FROM {schema}.planet_osm_{table} t CROSS JOIN search s WHERE t.way && s.bounds AND ST_Intersects(t.way,s.bounds) AND t.kind='{kind}' LIMIT 20001; ROLLBACK;"""
 try:raw=json.loads(pg(sql));entry={'table':table,'kind':kind,'zoom':z,'bbox_3857':bbox(z),'plan':raw[0]}
 except (subprocess.CalledProcessError,subprocess.TimeoutExpired,ValueError) as e:entry={'table':table,'kind':kind,'zoom':z,'error':type(e).__name__}
 results['representative_plans'].append(entry);print('REAL_EXPLAIN',table,kind,z,entry.get('plan',{}).get('Execution Time'),flush=True)
assert any('plan' in item for item in results['representative_plans']),results
(out/'database-and-explain.json').write_text(json.dumps(results,indent=2));print('REAL_PG_PLAN_AUDIT_OK',results['dataset'])
