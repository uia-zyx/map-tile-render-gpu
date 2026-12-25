-- Diagnostic oracle of original 815ab744d5 z9 composite at actual Tula tile
-- x=309, y=163. Same 1200 px shared-overlay halo, WGS84 segmentized bounds,
-- catalog leaf/parent filters, category-only SQL feature_zoom pushdown,
-- 20001 LIMIT and 32 MiB minus 1024 per-query byte budget in src/sources.rs.
\set ON_ERROR_STOP on
WITH search AS MATERIALIZED (
 SELECT ST_Transform(ST_Segmentize(ST_MakeEnvelope(33.969726562499986,52.1874047455997,41.2646484375,56.43820369358164,4326),0.25),3857) AS bounds
), stats AS (
SELECT 'landuse' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.areas t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'landuse' AND (COALESCE(t.category = ANY(ARRAY['farmland']::text[]),false) <> false) LIMIT 20001
  ) matched
UNION ALL
SELECT 'green' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.areas t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND (t."kind" = 'green' AND (t."category" <> 'forest' AND t."category" <> 'wood' AND t."category" <> 'scrub' AND t."category" <> 'heath')) AND (COALESCE(t.category = ANY(ARRAY['wood','forest','grassland','nature_reserve']::text[]),false) <> false) LIMIT 20001
  ) matched
UNION ALL
SELECT 'forest' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.areas t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND (t."kind" = 'green' AND (t."category" = 'forest' OR t."category" = 'wood' OR t."category" = 'scrub' OR t."category" = 'heath')) LIMIT 20001
  ) matched
UNION ALL
SELECT 'natural-areas' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.areas t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'natural' AND (COALESCE(t.category = ANY(ARRAY['glacier']::text[]),false) <> false) LIMIT 20001
  ) matched
UNION ALL
SELECT 'other-areas' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.areas t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND (t."kind" <> 'landuse' AND t."kind" <> 'green' AND t."kind" <> 'water' AND t."kind" <> 'building' AND t."kind" <> 'natural' AND t."kind" <> 'boundary') LIMIT 20001
  ) matched
UNION ALL
SELECT 'water' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.areas t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'water' AND (COALESCE(t.category = ANY(ARRAY['basin','swimming_pool','fountain']::text[]),false) <> true) LIMIT 20001
  ) matched
UNION ALL
SELECT 'coastline' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'coastline' LIMIT 20001
  ) matched
UNION ALL
SELECT 'secondary-roads' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'road' AND (t."category" = 'secondary' OR t."category" = 'tertiary' OR t."category" = 'secondary_link' OR t."category" = 'tertiary_link') AND (COALESCE(t.category = ANY(ARRAY['secondary']::text[]),false) <> false) LIMIT 20001
  ) matched
UNION ALL
SELECT 'admin-boundaries' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'boundary' LIMIT 20001
  ) matched
UNION ALL
SELECT 'major-roads' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'road' AND (t."category" = 'motorway' OR t."category" = 'trunk' OR t."category" = 'primary' OR t."category" = 'motorway_link' OR t."category" = 'trunk_link' OR t."category" = 'primary_link') AND (COALESCE(t.category = ANY(ARRAY['motorway','trunk','primary']::text[]),false) <> false) LIMIT 20001
  ) matched
UNION ALL
SELECT 'railways' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'rail' AND (COALESCE(t.category = ANY(ARRAY['rail']::text[]),false) <> false) LIMIT 20001
  ) matched
UNION ALL
SELECT 'misc-lines' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND (t."kind" <> 'rail' AND t."kind" <> 'waterway' AND t."kind" <> 'barrier' AND t."kind" <> 'coastline' AND (t."kind" <> 'road' OR (t."category" <> 'residential' AND t."category" <> 'service' AND t."category" <> 'unclassified' AND t."category" <> 'living_street' AND t."category" <> 'raceway' AND t."category" <> 'construction' AND t."category" <> 'footway' AND t."category" <> 'steps' AND t."category" <> 'pedestrian' AND t."category" <> 'path' AND t."category" <> 'cycleway' AND t."category" <> 'track' AND t."category" <> 'corridor' AND t."category" <> 'secondary' AND t."category" <> 'tertiary' AND t."category" <> 'secondary_link' AND t."category" <> 'tertiary_link' AND t."category" <> 'motorway' AND t."category" <> 'trunk' AND t."category" <> 'primary' AND t."category" <> 'motorway_link' AND t."category" <> 'trunk_link' AND t."category" <> 'primary_link')) AND t."kind" <> 'boundary') AND (COALESCE(t.category = ANY(ARRAY['administrative']::text[]),false) <> false) LIMIT 20001
  ) matched
UNION ALL
SELECT 'streams' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'waterway' AND (COALESCE(t.category = ANY(ARRAY['river']::text[]),false) <> false) LIMIT 20001
  ) matched
UNION ALL
SELECT 'places' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.points t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'place' AND (COALESCE(t.category = ANY(ARRAY['country','state','region','province','city','town']::text[]),false) <> false) LIMIT 20001
  ) matched
)
SELECT layer,matched,bytes,(matched>20000 OR bytes>33553408) AS over_budget
FROM stats ORDER BY over_budget DESC,layer;
