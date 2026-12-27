\pset pager off
\pset format unaligned
\pset tuples_only on
SET statement_timeout='30s';
SET plan_cache_mode=force_custom_plan;
-- Actual native bbox and predicates from the regional overview/detail renderer.
-- Representative Tula map extent and localized building tile. Same source
-- selection/simplification/WKB projection and row-count gate for both plans.
\echo WATER_OVERVIEW_MATERIALIZED
EXPLAIN (ANALYZE, BUFFERS, TIMING OFF, SUMMARY ON)
WITH search AS MATERIALIZED(SELECT ST_Transform(ST_MakeEnvelope(35.9,52.8,38.7,54.9,4326),3857) bounds),
matched AS MATERIALIZED (
  SELECT ST_AsBinary(ST_Transform(ST_SimplifyPreserveTopology(t.way,60),4326),'NDR') AS wkb
  FROM :"schema".planet_osm_polygon t CROSS JOIN search s
  WHERE t.way && ST_Envelope(s.bounds) AND ST_Intersects(t.way,s.bounds) AND t.kind='water'
  AND t.overview='yes' AND t.category IN ('water','riverbank','reservoir','bay')
  LIMIT 20001)
SELECT count(*),sum(octet_length(wkb)) FROM matched;
\echo WATER_OVERVIEW_INLINE
EXPLAIN (ANALYZE, BUFFERS, TIMING OFF, SUMMARY ON)
WITH search AS NOT MATERIALIZED(SELECT ST_Transform(ST_MakeEnvelope(35.9,52.8,38.7,54.9,4326),3857) bounds),
matched AS MATERIALIZED (
  SELECT ST_AsBinary(ST_Transform(ST_SimplifyPreserveTopology(t.way,60),4326),'NDR') AS wkb
  FROM :"schema".planet_osm_polygon t CROSS JOIN search s
  WHERE t.way && ST_Envelope(s.bounds) AND ST_Intersects(t.way,s.bounds) AND t.kind='water'
  AND t.overview='yes' AND t.category IN ('water','riverbank','reservoir','bay')
  LIMIT 20001)
SELECT count(*),sum(octet_length(wkb)) FROM matched;
\echo BUILDINGS_DETAIL_MATERIALIZED
EXPLAIN (ANALYZE, BUFFERS, TIMING OFF, SUMMARY ON)
WITH search AS MATERIALIZED(SELECT ST_Transform(ST_MakeEnvelope(37.59,54.18,37.64,54.21,4326),3857) bounds),
matched AS MATERIALIZED (
  SELECT ST_AsBinary(ST_Transform(t.way,4326),'NDR') AS wkb
  FROM :"schema".planet_osm_polygon t CROSS JOIN search s
  WHERE t.way && ST_Envelope(s.bounds) AND ST_Intersects(t.way,s.bounds) AND t.kind='building'
  LIMIT 20001)
SELECT count(*),sum(octet_length(wkb)) FROM matched;
\echo BUILDINGS_DETAIL_INLINE
EXPLAIN (ANALYZE, BUFFERS, TIMING OFF, SUMMARY ON)
WITH search AS NOT MATERIALIZED(SELECT ST_Transform(ST_MakeEnvelope(37.59,54.18,37.64,54.21,4326),3857) bounds),
matched AS MATERIALIZED (
  SELECT ST_AsBinary(ST_Transform(t.way,4326),'NDR') AS wkb
  FROM :"schema".planet_osm_polygon t CROSS JOIN search s
  WHERE t.way && ST_Envelope(s.bounds) AND ST_Intersects(t.way,s.bounds) AND t.kind='building'
  LIMIT 20001)
SELECT count(*),sum(octet_length(wkb)) FROM matched;

WITH search AS MATERIALIZED(SELECT ST_Transform(ST_MakeEnvelope(35.9,52.8,38.7,54.9,4326),3857) bounds), matched AS MATERIALIZED(
 SELECT t.id,md5(ST_AsBinary(ST_Transform(ST_SimplifyPreserveTopology(t.way,60),4326),'NDR')) AS digest
 FROM :"schema".planet_osm_polygon t CROSS JOIN search s
 WHERE t.way && ST_Envelope(s.bounds) AND ST_Intersects(t.way,s.bounds) AND t.kind='water' AND t.overview='yes' AND t.category IN ('water','riverbank','reservoir','bay')
 LIMIT 20001)
SELECT 'ROWS','water','materialized',count(*),md5(string_agg(id||':'||digest,',' ORDER BY id,digest)) FROM matched;

WITH search AS NOT MATERIALIZED(SELECT ST_Transform(ST_MakeEnvelope(35.9,52.8,38.7,54.9,4326),3857) bounds), matched AS MATERIALIZED(
 SELECT t.id,md5(ST_AsBinary(ST_Transform(ST_SimplifyPreserveTopology(t.way,60),4326),'NDR')) AS digest
 FROM :"schema".planet_osm_polygon t CROSS JOIN search s
 WHERE t.way && ST_Envelope(s.bounds) AND ST_Intersects(t.way,s.bounds) AND t.kind='water' AND t.overview='yes' AND t.category IN ('water','riverbank','reservoir','bay')
 LIMIT 20001)
SELECT 'ROWS','water','inline',count(*),md5(string_agg(id||':'||digest,',' ORDER BY id,digest)) FROM matched;

WITH search AS MATERIALIZED(SELECT ST_Transform(ST_MakeEnvelope(37.59,54.18,37.64,54.21,4326),3857) bounds), matched AS MATERIALIZED(
 SELECT t.id,md5(ST_AsBinary(ST_Transform(t.way,4326),'NDR')) AS digest
 FROM :"schema".planet_osm_polygon t CROSS JOIN search s
 WHERE t.way && ST_Envelope(s.bounds) AND ST_Intersects(t.way,s.bounds) AND t.kind='building'
 LIMIT 20001)
SELECT 'ROWS','buildings','materialized',count(*),md5(string_agg(id||':'||digest,',' ORDER BY id,digest)) FROM matched;

WITH search AS NOT MATERIALIZED(SELECT ST_Transform(ST_MakeEnvelope(37.59,54.18,37.64,54.21,4326),3857) bounds), matched AS MATERIALIZED(
 SELECT t.id,md5(ST_AsBinary(ST_Transform(t.way,4326),'NDR')) AS digest
 FROM :"schema".planet_osm_polygon t CROSS JOIN search s
 WHERE t.way && ST_Envelope(s.bounds) AND ST_Intersects(t.way,s.bounds) AND t.kind='building'
 LIMIT 20001)
SELECT 'ROWS','buildings','inline',count(*),md5(string_agg(id||':'||digest,',' ORDER BY id,digest)) FROM matched;
