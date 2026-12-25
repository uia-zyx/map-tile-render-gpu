\set ON_ERROR_STOP on
DO $$
BEGIN
 IF NOT EXISTS (SELECT 1 FROM cfo_meta.import_state WHERE status='ready') THEN RAISE EXCEPTION 'not ready'; END IF;
 IF (SELECT count(*) FROM cfo_raw.nodes) < 1000 OR (SELECT count(*) FROM cfo_raw.ways)<1000 OR (SELECT count(*) FROM cfo_raw.relations)=0 THEN
    RAISE EXCEPTION 'missing raw geometry'; END IF;
 IF (SELECT count(*) FROM map_cfo.points)<1000 OR (SELECT count(*) FROM map_cfo.lines)<1000 OR (SELECT count(*) FROM map_cfo.areas)<1000 THEN
    RAISE EXCEPTION 'missing render geometry'; END IF;
 IF NOT EXISTS (SELECT 1 FROM cfo_raw.nodes WHERE tags?'addr:housenumber' OR tags?'source' OR tags?'contact:website')
    AND NOT EXISTS (SELECT 1 FROM cfo_raw.ways WHERE tags?'addr:housenumber' OR tags?'source' OR tags?'contact:website') THEN
    RAISE EXCEPTION 'expected non-theme raw tags'; END IF;
 IF EXISTS (SELECT 1 FROM map_cfo.points WHERE tags?'addr:housenumber' OR tags?'contact:website') OR
    EXISTS (SELECT 1 FROM map_cfo.areas WHERE tags?'addr:housenumber' OR tags?'contact:website') THEN
    RAISE EXCEPTION 'private raw tags leaked'; END IF;
 IF has_schema_privilege('cfo_reader','cfo_raw','USAGE') OR has_schema_privilege('cfo_reader','cfo_middle','USAGE')
 OR has_table_privilege('cfo_reader','map_cfo.areas','INSERT') OR NOT has_table_privilege('cfo_reader','map_cfo.areas','SELECT') THEN
    RAISE EXCEPTION 'reader privilege mismatch'; END IF;
 IF cfo_meta.quarter('{"building:material":"brick"}',NULL)->>'map:quarter_class'<>'noncombustible'
 OR cfo_meta.quarter('{"building:material":"brick","fireproof":"no"}',NULL)->>'map:quarter_class'<>'unknown'
 OR cfo_meta.quarter('{"building:material":"wood","fireproof":"yes"}',NULL)->>'map:quarter_class'<>'unknown'
 OR cfo_meta.quarter('{"place":"town"}',NULL)->>'map:quarter_class'<>'urban_type'
 OR cfo_meta.quarter('{"place":"village"}',NULL)->>'map:quarter_class'<>'rural'
 OR cfo_meta.quarter('{"place":"city"}','rural')->>'map:quarter_class'<>'unknown' THEN
    RAISE EXCEPTION 'quarter provenance violation'; END IF;
 IF NOT cfo_meta.quarter_material_majority(100,60,2) OR cfo_meta.quarter_material_majority(100,59.9,3)
 OR cfo_meta.quarter_material_majority(100,100,1) OR cfo_meta.quarter_material_majority(0,0,2) THEN
    RAISE EXCEPTION 'material majority threshold violation'; END IF;
 IF EXISTS (SELECT 1 FROM map_cfo.areas WHERE tags->>'map:quarter_basis'='contained_buildings_material_majority'
    AND (kind<>'landuse' OR tags->>'map:quarter_class'<>'noncombustible' OR tags->>'map:quarter_source_class'<>'unknown'
      OR (tags->>'map:quarter_material_proven_count')::bigint<2 OR (tags->>'map:quarter_material_area_fraction')::numeric<0.60
      OR tags ?| ARRAY['building:material','building:fireproof','fireproof'])) THEN
    RAISE EXCEPTION 'quarter lacks material majority evidence'; END IF;
 IF EXISTS (SELECT 1 FROM map_cfo.overview_areas WHERE kind='building') OR
    EXISTS (SELECT 1 FROM map_cfo.overview_points WHERE kind<>'place' OR name='') THEN
    RAISE EXCEPTION 'overview selection violation'; END IF;
 IF NOT EXISTS (SELECT 1 FROM map_cfo.overview_lines WHERE kind='road') THEN
    RAISE EXCEPTION 'overview has no road network'; END IF;
 IF EXISTS (
   SELECT 1 FROM
    (SELECT tags->>'map:quarter_class' AS cls,count(*) AS n FROM map_cfo.areas WHERE kind='building' GROUP BY 1) a
    FULL JOIN
    (SELECT tags->>'map:quarter_class' AS cls,sum(member_count) AS n FROM map_cfo.mid_buildings GROUP BY 1) b USING(cls)
   WHERE a.n IS DISTINCT FROM b.n
 ) OR EXISTS (SELECT 1 FROM map_cfo.mid_buildings WHERE member_count<=0 OR geom IS NULL OR ST_IsEmpty(geom) OR NOT ST_IsValid(geom)) THEN
    RAISE EXCEPTION 'midscale class membership or geometry mismatch'; END IF;
 IF EXISTS (SELECT 1 FROM map_cfo.areas WHERE tags?'map:quarter_class' AND tags->>'map:quarter_class' NOT IN ('noncombustible','urban_type','rural','unknown')) THEN RAISE EXCEPTION 'invalid derived category'; END IF;
END $$;
SELECT pg_database_size(current_database()) AS actual_database_bytes,pg_size_pretty(pg_database_size(current_database())) AS actual_database_size;
SELECT 'raw nodes' AS layer,count(*) FROM cfo_raw.nodes UNION ALL SELECT 'raw ways',count(*) FROM cfo_raw.ways UNION ALL SELECT 'raw relations',count(*) FROM cfo_raw.relations
UNION ALL SELECT 'render points',count(*) FROM map_cfo.points UNION ALL SELECT 'render lines',count(*) FROM map_cfo.lines UNION ALL SELECT 'render areas',count(*) FROM map_cfo.areas;
SELECT kind,tags->>'map:quarter_class' AS class,tags->>'map:quarter_basis' AS basis,count(*)
FROM map_cfo.areas WHERE tags?'map:quarter_class' GROUP BY 1,2,3 ORDER BY 1,2,3;
SELECT 'overview areas' AS layer,count(*) FROM map_cfo.overview_areas UNION ALL SELECT 'overview lines',count(*) FROM map_cfo.overview_lines UNION ALL SELECT 'overview points',count(*) FROM map_cfo.overview_points;
SELECT tags->>'map:quarter_class' AS class,count(*) AS grid_groups,sum(member_count) AS original_footprints FROM map_cfo.mid_buildings GROUP BY 1 ORDER BY 1;
SELECT schemaname,relname,pg_total_relation_size(quote_ident(schemaname)||'.'||quote_ident(relname)) AS table_bytes
FROM pg_stat_user_tables WHERE schemaname IN ('cfo_raw','cfo_middle','map_cfo') ORDER BY 1,2;
