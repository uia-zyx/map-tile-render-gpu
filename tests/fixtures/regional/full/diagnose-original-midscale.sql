-- Diagnostic oracle of original 815ab744d5 z12 composite at actual Tula tile
-- x=2476, y=1311. Same 1200 px shared-overlay halo, WGS84 segmentized bounds,
-- catalog leaf/parent filters, category-only SQL feature_zoom pushdown,
-- 20001 LIMIT and 32 MiB minus 1024 per-query byte budget in src/sources.rs.
\set ON_ERROR_STOP on
WITH search AS MATERIALIZED (
 SELECT ST_Transform(ST_Segmentize(ST_MakeEnvelope(37.20520019531251,53.92051610357605,38.11706542968751,54.454073325223376,4326),0.25),3857) AS bounds
), stats AS (
SELECT 'landuse' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.areas t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'landuse' AND (COALESCE(t.category = ANY(ARRAY['residential','commercial','industrial','retail','institutional','civic','education','religious']::text[]),false) <> false) LIMIT 20001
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
SELECT 'buildings' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.areas t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'building' LIMIT 20001
  ) matched
UNION ALL
SELECT 'minor-roads' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'road' AND (t."category" = 'residential' OR t."category" = 'service' OR t."category" = 'unclassified' OR t."category" = 'living_street' OR t."category" = 'raceway' OR t."category" = 'construction') AND (COALESCE(t.category = ANY(ARRAY['residential','unclassified']::text[]),false) <> false) LIMIT 20001
  ) matched
UNION ALL
SELECT 'secondary-roads' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'road' AND (t."category" = 'secondary' OR t."category" = 'tertiary' OR t."category" = 'secondary_link' OR t."category" = 'tertiary_link') AND (COALESCE(t.category = ANY(ARRAY['tertiary_link']::text[]),false) <> true) LIMIT 20001
  ) matched
UNION ALL
SELECT 'admin-boundaries' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'boundary' LIMIT 20001
  ) matched
UNION ALL
SELECT 'major-roads' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'road' AND (t."category" = 'motorway' OR t."category" = 'trunk' OR t."category" = 'primary' OR t."category" = 'motorway_link' OR t."category" = 'trunk_link' OR t."category" = 'primary_link') LIMIT 20001
  ) matched
UNION ALL
SELECT 'railways' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'rail' AND (COALESCE(t.category = ANY(ARRAY['tram','funicular','abandoned','disused']::text[]),false) <> true) LIMIT 20001
  ) matched
UNION ALL
SELECT 'misc-lines' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND (t."kind" <> 'rail' AND t."kind" <> 'waterway' AND t."kind" <> 'barrier' AND t."kind" <> 'coastline' AND (t."kind" <> 'road' OR (t."category" <> 'residential' AND t."category" <> 'service' AND t."category" <> 'unclassified' AND t."category" <> 'living_street' AND t."category" <> 'raceway' AND t."category" <> 'construction' AND t."category" <> 'footway' AND t."category" <> 'steps' AND t."category" <> 'pedestrian' AND t."category" <> 'path' AND t."category" <> 'cycleway' AND t."category" <> 'track' AND t."category" <> 'corridor' AND t."category" <> 'secondary' AND t."category" <> 'tertiary' AND t."category" <> 'secondary_link' AND t."category" <> 'tertiary_link' AND t."category" <> 'motorway' AND t."category" <> 'trunk' AND t."category" <> 'primary' AND t."category" <> 'motorway_link' AND t."category" <> 'trunk_link' AND t."category" <> 'primary_link')) AND t."kind" <> 'boundary') AND (COALESCE(t.category = ANY(ARRAY['administrative','line','runway']::text[]),false) <> false) LIMIT 20001
  ) matched
UNION ALL
SELECT 'streams' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.lines t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'waterway' AND (COALESCE(t.category = ANY(ARRAY['river','canal','stream']::text[]),false) <> false) LIMIT 20001
  ) matched
UNION ALL
SELECT 'places' AS layer,count(*) AS matched,coalesce(sum(octet_length(feature::text)),0)::bigint AS bytes FROM (
    SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),9,0)::jsonb,'properties',to_jsonb(t)-'geom') AS feature
    FROM map_region.points t CROSS JOIN search s WHERE t.geom && ST_Envelope(s.bounds) AND ST_Intersects(t.geom,s.bounds) AND t."kind" = 'place' AND (COALESCE(t.category = ANY(ARRAY['country','state','quarter','neighbourhood','locality','isolated_dwelling']::text[]),false) <> true) LIMIT 20001
  ) matched
)
SELECT layer,matched,bytes,(matched>20000 OR bytes>33553408) AS over_budget
FROM stats ORDER BY over_budget DESC,layer;
