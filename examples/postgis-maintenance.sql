\pset pager off
\timing on
SET search_path = pg_catalog, public;
SET lock_timeout = '2s';
SET statement_timeout = '15min';
-- Same session lock as the importer; never analyze a changing generation.
DO $guard$
BEGIN
  IF NOT pg_try_advisory_lock(726592031) THEN
    RAISE EXCEPTION 'Import or maintenance already running; retry later';
  END IF;
  IF to_regclass('region_control.active') IS NULL OR to_regclass('region_control.staged') IS NULL THEN
    RAISE EXCEPTION 'Not a managed regional example database';
  END IF;
  IF EXISTS (SELECT 1 FROM region_control.staged) THEN
    RAISE EXCEPTION 'Unfinished import; preserve staged data and inspect first';
  END IF;
  IF NOT EXISTS (SELECT 1 FROM region_control.active WHERE singleton AND magic='map-tile-render-regional-v1'
      AND manifest->>'render_mode'='direct' AND manifest->>'generation' ~ '^[0-9a-f]{16}$') THEN
    RAISE EXCEPTION 'No validated active direct regional generation';
  END IF;
END
$guard$;
SELECT 'map_region_' || (manifest->>'generation') AS region_schema
FROM region_control.active WHERE singleton \gset
-- Require the three actual physical managed OSM tables and native 3857
-- geometry metadata; never act on views, renamed or external tables.
SELECT count(*)=3 AS valid_tables
FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
JOIN pg_attribute a ON a.attrelid=c.oid AND a.attname='way' AND NOT a.attisdropped
WHERE n.nspname=:'region_schema' AND c.relkind='r'
  AND c.relname IN ('planet_osm_point','planet_osm_line','planet_osm_polygon')
  AND a.atttypid='geometry'::regtype AND postgis_typmod_srid(a.atttypmod)=3857 \gset
\if :valid_tables
\else
  DO $$ BEGIN RAISE EXCEPTION 'Active generation has missing/unexpected geometry tables'; END $$;
\endif
\echo Active generation :region_schema
SELECT name,setting,unit FROM pg_settings WHERE name IN
  ('shared_buffers','effective_cache_size','work_mem','maintenance_work_mem','autovacuum_work_mem',
   'random_page_cost','effective_io_concurrency','maintenance_io_concurrency','max_connections','max_parallel_workers','max_parallel_workers_per_gather',
   'max_parallel_maintenance_workers','default_statistics_target') ORDER BY name;
\if :analyze
  SELECT set_config('default_statistics_target', :'stats_target', false);
  -- Standard ANALYZE only: no VACUUM FULL, index build, rewrite, UPDATE,
  -- schema operations, or manifest/generation change. Locks are bounded.
  SELECT format('ANALYZE VERBOSE %I.%I', :'region_schema', t)
  FROM unnest(ARRAY['planet_osm_point','planet_osm_line','planet_osm_polygon']) t \gexec
\endif
SELECT c.relname AS table_name, c.reltuples::bigint AS estimated_rows,
  pg_size_pretty(pg_total_relation_size(c.oid)) AS total_size,
  pg_size_pretty(pg_relation_size(c.oid)) AS heap_size,
  pg_size_pretty(pg_indexes_size(c.oid)) AS indexes_size,
  COALESCE(s.seq_scan,0) AS sequential_scans, COALESCE(s.idx_scan,0) AS index_scans,
  s.n_live_tup,s.n_dead_tup,s.last_analyze,s.last_autoanalyze,
  EXISTS (SELECT 1 FROM pg_index i JOIN pg_class x ON x.oid=i.indexrelid
    JOIN pg_am am ON am.oid=x.relam JOIN pg_attribute a ON a.attrelid=c.oid AND a.attname='way'
    WHERE i.indrelid=c.oid AND i.indisvalid AND i.indisready AND i.indpred IS NULL
      AND am.amname='gist' AND i.indkey[0]=a.attnum) AS has_valid_full_spatial_gist
FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
LEFT JOIN pg_stat_all_tables s ON s.relid=c.oid
WHERE n.nspname=:'region_schema' AND c.relname IN ('planet_osm_point','planet_osm_line','planet_osm_polygon')
ORDER BY 1;
SELECT c.relname AS table_name,x.relname AS index_name,i.indisvalid,i.indisready,
  pg_get_indexdef(i.indexrelid) AS definition
FROM pg_index i JOIN pg_class c ON c.oid=i.indrelid
JOIN pg_class x ON x.oid=i.indexrelid JOIN pg_namespace n ON n.oid=c.relnamespace
WHERE n.nspname=:'region_schema' AND c.relname IN ('planet_osm_point','planet_osm_line','planet_osm_polygon')
ORDER BY 1,2;
SELECT tablename,attname,null_frac,n_distinct FROM pg_stats
WHERE schemaname=:'region_schema' AND tablename IN ('planet_osm_point','planet_osm_line','planet_osm_polygon')
AND attname IN ('kind','category','overview','way') ORDER BY 1,2;
SELECT pg_advisory_unlock(726592031);
