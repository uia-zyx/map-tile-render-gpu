\set ON_ERROR_STOP on
DO $$
BEGIN
 IF NOT EXISTS (SELECT 1 FROM region_control.active WHERE magic='map-tile-render-regional-v1' AND manifest->>'render_mode'='direct') THEN RAISE EXCEPTION 'not ready'; END IF;
 IF (SELECT count(*) FROM map_region.planet_osm_point)<1000 OR (SELECT count(*) FROM map_region.planet_osm_line)<1000 OR (SELECT count(*) FROM map_region.planet_osm_polygon)<1000 THEN RAISE EXCEPTION 'missing render geometry'; END IF;
 IF (SELECT count(*) FROM pg_tables WHERE schemaname IN ('map_region','region_raw','region_middle','region_meta'))<>3 THEN RAISE EXCEPTION 'extra physical tables'; END IF;
 IF EXISTS (SELECT 1 FROM map_region.planet_osm_point WHERE tags?'addr:housenumber' OR tags?'contact:website')
    OR EXISTS (SELECT 1 FROM map_region.planet_osm_polygon WHERE tags?'addr:housenumber' OR tags?'contact:website') THEN RAISE EXCEPTION 'non-theme tags leaked'; END IF;
 IF has_schema_privilege('region_reader','region_raw','USAGE') OR has_schema_privilege('region_reader','region_middle','USAGE')
 OR has_table_privilege('region_reader','map_region.planet_osm_polygon','INSERT') OR NOT has_table_privilege('region_reader','map_region.planet_osm_polygon','SELECT') THEN RAISE EXCEPTION 'reader privilege mismatch'; END IF;
 IF EXISTS (SELECT 1 FROM map_region.planet_osm_polygon WHERE overview='yes' AND kind='building') OR
    EXISTS (SELECT 1 FROM map_region.planet_osm_point WHERE overview='yes' AND (kind<>'place' OR name='')) THEN RAISE EXCEPTION 'overview selection violation'; END IF;
 IF NOT EXISTS (SELECT 1 FROM map_region.planet_osm_line WHERE overview='yes' AND kind='road') THEN RAISE EXCEPTION 'overview has no road network'; END IF;
 IF EXISTS (SELECT 1 FROM map_region.planet_osm_polygon WHERE tags?'map:quarter_class' AND
    (tags->>'map:quarter_class' NOT IN ('noncombustible','urban_type','rural','unknown') OR
     (tags->>'map:quarter_basis' NOT IN ('explicit_fireproof_tag','unclassified') AND
      tags->>'map:quarter_basis' NOT LIKE 'material_proxy:%' AND tags->>'map:quarter_basis' NOT LIKE 'direct_place:%')))
 THEN RAISE EXCEPTION 'unexpected inferred class'; END IF;
END $$;
SELECT pg_database_size(current_database()) AS actual_database_bytes,pg_size_pretty(pg_database_size(current_database())) AS actual_database_size;
SELECT 'points' AS layer,count(*) FROM map_region.planet_osm_point UNION ALL SELECT 'lines',count(*) FROM map_region.planet_osm_line UNION ALL SELECT 'areas',count(*) FROM map_region.planet_osm_polygon;
SELECT kind,tags->>'map:quarter_class' AS class,tags->>'map:quarter_basis' AS basis,count(*)
FROM map_region.planet_osm_polygon WHERE tags?'map:quarter_class' GROUP BY 1,2,3 ORDER BY 1,2,3;
SELECT 'overview areas' AS layer,count(*) FROM map_region.planet_osm_polygon WHERE overview='yes' UNION ALL SELECT 'overview lines',count(*) FROM map_region.planet_osm_line WHERE overview='yes' UNION ALL SELECT 'overview points',count(*) FROM map_region.planet_osm_point WHERE overview='yes';
SELECT schemaname,relname,pg_total_relation_size(quote_ident(schemaname)||'.'||quote_ident(relname)) AS table_bytes
FROM pg_stat_user_tables WHERE schemaname IN ('region_raw','region_middle','map_region') ORDER BY 1,2;
