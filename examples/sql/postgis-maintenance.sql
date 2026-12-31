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
-- Require the three canonical roots and exact committed inventory. For
-- Osmium, analyze only verified descendants of those roots, never quarantine
-- or operator-owned relations. Existing Flex generations remain supported.
WITH m AS (
  SELECT manifest FROM region_control.active WHERE singleton
), declared AS (
  SELECT r->>1 AS name,r->>2 AS kind FROM m,
    jsonb_array_elements(manifest#>'{inventory,relations}') r WHERE r->>0=:'region_schema'
), actual AS (
  SELECT c.relname::text AS name,c.relkind::text AS kind FROM pg_class c
  JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=:'region_schema'
), roots AS (
  SELECT c.oid,c.relname,c.relkind FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
  JOIN pg_attribute a ON a.attrelid=c.oid AND a.attname='way' AND NOT a.attisdropped
  CROSS JOIN m
  WHERE n.nspname=:'region_schema' AND c.relname IN ('planet_osm_point','planet_osm_line','planet_osm_polygon')
  AND c.relkind=(CASE WHEN manifest#>>'{settings,import_profile}'='osmium' THEN 'p' ELSE 'r' END)::"char"
  AND COALESCE(manifest#>>'{settings,import_profile}','flex') IN ('osmium','flex')
  AND a.atttypid='geometry'::regtype AND postgis_typmod_srid(a.atttypmod)=3857
), tree AS (
  SELECT oid FROM roots
  UNION SELECT d.relid::oid FROM roots CROSS JOIN LATERAL pg_partition_tree(roots.oid) d
), validated AS (
  SELECT c.relname::text AS name FROM tree JOIN pg_class c ON c.oid=tree.oid
  JOIN pg_namespace n ON n.oid=c.relnamespace
  JOIN pg_attribute a ON a.attrelid=c.oid AND a.attname='way' AND NOT a.attisdropped
  WHERE n.nspname=:'region_schema' AND c.relkind IN ('r','p')
  AND a.atttypid='geometry'::regtype AND postgis_typmod_srid(a.atttypmod)=3857
)
SELECT (SELECT count(*) FROM roots)=3 AND
  NOT EXISTS ((SELECT * FROM declared EXCEPT SELECT * FROM actual)
    UNION ALL (SELECT * FROM actual EXCEPT SELECT * FROM declared)) AND
  (SELECT count(*) FROM tree)=(SELECT count(*) FROM validated) AND
  NOT EXISTS (SELECT 1 FROM actual WHERE kind IN ('p','r') AND name<>'osm_invalid_geometry'
    AND name NOT IN (SELECT name FROM validated)) AND
  NOT EXISTS (SELECT 1 FROM pg_inherits i JOIN pg_class c ON c.oid=i.inhrelid JOIN pg_namespace cn ON cn.oid=c.relnamespace
    JOIN pg_class p ON p.oid=i.inhparent JOIN pg_namespace pn ON pn.oid=p.relnamespace
    WHERE (cn.nspname=:'region_schema' OR pn.nspname=:'region_schema') AND cn.nspname<>pn.nspname)
  AS valid_tables, (SELECT array_agg(name ORDER BY name) FROM validated) AS maintained_tables \gset
\if :valid_tables
\else
  DO $$ BEGIN RAISE EXCEPTION 'Active generation has missing/unexpected geometry tables or partition inventory'; END $$;
\endif
\echo Active generation :region_schema
SELECT name,setting,unit FROM pg_settings WHERE name IN
  ('shared_buffers','effective_cache_size','work_mem','maintenance_work_mem','autovacuum_work_mem',
   'random_page_cost','effective_io_concurrency','maintenance_io_concurrency','max_connections','max_parallel_workers','max_parallel_workers_per_gather',
   'max_parallel_maintenance_workers','default_statistics_target','jit','autovacuum_max_workers',
   'autovacuum_analyze_scale_factor','autovacuum_vacuum_scale_factor','track_io_timing') ORDER BY name;
-- Cumulative per-database evidence. No query text or credentials.
SELECT stats_reset, numbackends, blks_hit, blks_read,
  round(100.0*blks_hit/nullif(blks_hit::numeric+blks_read,0),2) AS shared_buffer_hit_pct,
  temp_files, pg_size_pretty(temp_bytes) AS temp_bytes, deadlocks,
  blk_read_time,blk_write_time
FROM pg_stat_database WHERE datname=current_database();
\if :analyze
  SELECT set_config('default_statistics_target', :'stats_target', false);
  -- Standard ANALYZE only: no VACUUM FULL, index build, rewrite, UPDATE,
  -- schema operations, or manifest/generation change. Locks are bounded.
  SELECT format('ANALYZE VERBOSE %I.%I', :'region_schema', t)
  FROM unnest(:'maintained_tables'::text[]) t \gexec
\endif
SELECT c.relname AS table_name, c.reltuples::bigint AS estimated_rows,
  pg_size_pretty(pg_total_relation_size(c.oid)) AS total_size,
  pg_size_pretty(pg_relation_size(c.oid)) AS heap_size,
  pg_size_pretty(pg_indexes_size(c.oid)) AS indexes_size,
  COALESCE(s.seq_scan,0) AS sequential_scans, COALESCE(s.idx_scan,0) AS index_scans,
  s.n_live_tup,s.n_dead_tup,s.n_mod_since_analyze,s.last_analyze,s.last_autoanalyze,
  s.last_vacuum,s.last_autovacuum,
  EXISTS (SELECT 1 FROM pg_index i JOIN pg_class x ON x.oid=i.indexrelid
    JOIN pg_am am ON am.oid=x.relam JOIN pg_attribute a ON a.attrelid=c.oid AND a.attname='way'
    WHERE i.indrelid=c.oid AND i.indisvalid AND i.indisready AND i.indpred IS NULL
      AND am.amname='gist' AND i.indkey[0]=a.attnum) AS has_valid_full_spatial_gist
FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
LEFT JOIN pg_stat_all_tables s ON s.relid=c.oid
WHERE n.nspname=:'region_schema' AND c.relname=ANY(:'maintained_tables'::text[])
ORDER BY 1;
SELECT c.relname AS table_name,x.relname AS index_name,i.indisvalid,i.indisready,
  coalesce(si.idx_scan,0) AS index_scans, pg_size_pretty(pg_relation_size(x.oid)) AS size,
  pg_get_indexdef(i.indexrelid) AS definition
FROM pg_index i JOIN pg_class c ON c.oid=i.indrelid
JOIN pg_class x ON x.oid=i.indexrelid JOIN pg_namespace n ON n.oid=c.relnamespace
LEFT JOIN pg_stat_all_indexes si ON si.indexrelid=x.oid
WHERE n.nspname=:'region_schema' AND c.relname=ANY(:'maintained_tables'::text[])
ORDER BY 1,2;
SELECT tablename,attname,null_frac,n_distinct FROM pg_stats
WHERE schemaname=:'region_schema' AND tablename=ANY(:'maintained_tables'::text[])
AND attname IN ('kind','category','overview','way') ORDER BY 1,2;
SELECT pg_advisory_unlock(726592031);
