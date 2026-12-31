\set ON_ERROR_STOP on
DO $$
DECLARE
  m jsonb;
  actual_count bigint;
  family text;
  leaf text;
  expected_parents text[] := ARRAY['osm_green','osm_point_nature','osm_roads','planet_osm_line','planet_osm_point','planet_osm_polygon'];
  expected_leaves text[] := ARRAY['osm_area_other','osm_area_poi','osm_barriers','osm_boundaries','osm_building_parts','osm_buildings','osm_coastlines','osm_forests','osm_green_other','osm_invalid_geometry','osm_landuse','osm_line_other','osm_natural','osm_paths','osm_places','osm_poi','osm_point_buildings','osm_point_infrastructure','osm_point_nature_other','osm_point_other','osm_point_transport','osm_railways','osm_roads_local','osm_roads_major','osm_roads_other','osm_roads_secondary','osm_settlements','osm_trees','osm_water','osm_waterways'];
  expected_indexes text[];
  actual_names text[];
BEGIN
 IF NOT EXISTS (SELECT 1 FROM region_control.active WHERE magic='map-tile-render-regional-v1' AND manifest->>'render_mode'='direct') THEN RAISE EXCEPTION 'not ready'; END IF;
 IF (SELECT count(*) FROM map_region.planet_osm_point)<1000 OR (SELECT count(*) FROM map_region.planet_osm_line)<1000 OR (SELECT count(*) FROM map_region.planet_osm_polygon)<1000 THEN RAISE EXCEPTION 'missing render geometry'; END IF;
 -- Verify exact independent thematic inventory, not merely a larger table count.
 SELECT manifest INTO STRICT m FROM region_control.active;
 IF m#>>'{settings,import_profile}' IS DISTINCT FROM 'osmium' THEN RAISE EXCEPTION 'new import not Osmium'; END IF;
 IF EXISTS (SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname IN ('region_raw','region_middle','region_meta')) THEN RAISE EXCEPTION 'unexpected scratch relations retained'; END IF;
 SELECT array_agg(c.relname::text ORDER BY c.relname::text COLLATE "C") INTO actual_names
 FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='map_region' AND c.relkind='p';
 IF actual_names IS DISTINCT FROM expected_parents THEN RAISE EXCEPTION 'unexpected thematic parents: %',actual_names; END IF;
 SELECT array_agg(c.relname::text ORDER BY c.relname::text COLLATE "C") INTO actual_names
 FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='map_region' AND c.relkind='r';
 IF actual_names IS DISTINCT FROM expected_leaves THEN RAISE EXCEPTION 'unexpected thematic physical tables: %',actual_names; END IF;
 SELECT array_agg(name ORDER BY name COLLATE "C") INTO expected_indexes FROM (
   SELECT 'ix_'||name||suffix AS name FROM unnest(expected_leaves) name
   CROSS JOIN unnest(ARRAY['_way','_kind_category','_overview']) suffix WHERE name<>'osm_invalid_geometry'
   UNION ALL SELECT 'osm_invalid_geometry_pkey'
 ) q;
 SELECT array_agg(c.relname::text ORDER BY c.relname::text COLLATE "C") INTO actual_names
 FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='map_region' AND c.relkind='i';
 IF actual_names IS DISTINCT FROM expected_indexes THEN RAISE EXCEPTION 'unexpected thematic indexes: %',actual_names; END IF;
 -- Independently compare actual schema objects with committed inventory.
 IF (SELECT jsonb_agg(jsonb_build_array(n.nspname,c.relname,c.relkind) ORDER BY n.nspname::text COLLATE "C",c.relname::text COLLATE "C",c.relkind)
 FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='map_region')
 IS DISTINCT FROM (SELECT jsonb_agg(r ORDER BY (r->>0) COLLATE "C",(r->>1) COLLATE "C",(r->>2) COLLATE "C") FROM jsonb_array_elements(m#>'{inventory,relations}') r)
 OR m#>'{inventory,functions}' IS DISTINCT FROM '[]'::jsonb THEN RAISE EXCEPTION 'manifest inventory mismatch'; END IF;
 IF EXISTS (
   SELECT 1 FROM pg_inherits i JOIN pg_class c ON c.oid=i.inhrelid JOIN pg_namespace n ON n.oid=c.relnamespace
   JOIN pg_class p ON p.oid=i.inhparent JOIN pg_namespace pn ON pn.oid=p.relnamespace
   WHERE (n.nspname='map_region' OR pn.nspname='map_region')
     AND (n.nspname<>'map_region' OR pn.nspname<>'map_region')
 ) THEN RAISE EXCEPTION 'foreign partition attachment'; END IF;
 IF (SELECT count(*) FROM pg_inherits i JOIN pg_class c ON c.oid=i.inhrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='map_region')<>32 THEN RAISE EXCEPTION 'unexpected thematic partition edges'; END IF;
 IF (SELECT count(*) FROM pg_partition_tree('map_region.planet_osm_point'))<>10
 OR (SELECT count(*) FROM pg_partition_tree('map_region.planet_osm_line'))<>13
 OR (SELECT count(*) FROM pg_partition_tree('map_region.planet_osm_polygon'))<>12
 THEN RAISE EXCEPTION 'unexpected family partition topology'; END IF;
 FOREACH family IN ARRAY ARRAY['point','line','polygon'] LOOP
   EXECUTE format('SELECT count(*) FROM map_region.planet_osm_%I',family) INTO actual_count;
   IF actual_count IS DISTINCT FROM (m#>>ARRAY['osmium','render_rows',family])::bigint THEN RAISE EXCEPTION 'render row accounting mismatch: %',family; END IF;
 END LOOP;
 IF (SELECT count(*) FROM map_region.osm_invalid_geometry) IS DISTINCT FROM
    (SELECT coalesce(sum(value::bigint),0) FROM jsonb_each_text(m#>'{osmium,quarantined_geometry}'))
 THEN RAISE EXCEPTION 'quarantine accounting mismatch'; END IF;
 IF (m#>>'{osmium,represented_relation_ids}')::bigint+(m#>>'{osmium,relations_not_rendered}')::bigint
 IS DISTINCT FROM (m#>>'{snapshot,counts,relations}')::bigint
 THEN RAISE EXCEPTION 'source relation accounting mismatch'; END IF;
 -- Unlike the old Flex allowlist, Osmium intentionally preserves all exported
 -- properties. Actual Tula includes non-theme addresses: enforce retention.
 IF NOT EXISTS (SELECT 1 FROM map_region.planet_osm_point WHERE tags?'addr:housenumber' OR tags?'contact:website')
    OR NOT EXISTS (SELECT 1 FROM map_region.planet_osm_polygon WHERE tags?'addr:housenumber' OR tags?'contact:website')
 THEN RAISE EXCEPTION 'expected complete exported tags missing'; END IF;
 IF has_table_privilege('region_reader','map_region.osm_invalid_geometry','SELECT') THEN RAISE EXCEPTION 'quarantine exposed to reader'; END IF;
 FOREACH leaf IN ARRAY expected_parents||array_remove(expected_leaves,'osm_invalid_geometry') LOOP
   IF NOT has_table_privilege('region_reader','map_region.'||leaf,'SELECT')
      OR has_table_privilege('region_reader','map_region.'||leaf,'INSERT,UPDATE,DELETE,TRUNCATE')
   THEN RAISE EXCEPTION 'reader privilege mismatch: %',leaf; END IF;
 END LOOP;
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
