\pset pager off
\pset format unaligned
\pset tuples_only on
BEGIN READ ONLY;
SET LOCAL statement_timeout='30s';
SET LOCAL plan_cache_mode=force_custom_plan;
-- Real Tula data. Three coarse-scale thresholds, alternating plan order,
-- actual full selection/count/geometry encoding with no source modifications.
WITH thresholds(threshold) AS (VALUES (2000000::bigint),(200000000),(1000000000000000)),
modes(mode) AS (VALUES ('legacy'),('single_box')),
layers(layer,filter) AS (VALUES
 ('forest',$f$t.kind='green' AND (t.category='forest' OR t.category='wood' OR t.category='scrub') AND (t.category::text COLLATE "C"=ANY(ARRAY['scrub']::text[])) IS NOT TRUE$f$),
 ('water',$f$t.kind='water' AND t.category IN ('water','riverbank','reservoir','bay')$f$),
 ('landuse',$f$t.kind='landuse' AND t.category='farmland'$f$),
 ('green',$f$t.kind='green' AND t.category IN ('grassland','meadow','grass','scrub','park','garden','orchard','nature_reserve')$f$)
),
predicates AS (
  SELECT threshold,mode,CASE mode WHEN 'legacy' THEN format(
    $old$ST_Intersects(t.way,s.bounds) AND ((ST_XMax(Box3D(t.way))-ST_XMin(Box3D(t.way)))*(ST_YMax(Box3D(t.way))-ST_YMin(Box3D(t.way))) >= %s::float8 OR ST_XMin(Box3D(t.way)) < -20037500 OR ST_XMax(Box3D(t.way)) > 20037500)$old$,threshold)
  ELSE format(
    $new$CASE WHEN (SELECT ((ST_XMax(b.bounds)-ST_XMin(b.bounds))*(ST_YMax(b.bounds)-ST_YMin(b.bounds)) >= %s::float8 OR ST_XMin(b.bounds) < -20037500 OR ST_XMax(b.bounds)>20037500) FROM (SELECT Box3D(t.way) AS bounds OFFSET 0) b) THEN ST_Intersects(t.way,s.bounds) ELSE FALSE END$new$,threshold) END AS predicate
  FROM thresholds CROSS JOIN modes
), queries AS (
  SELECT threshold,mode,layer,format($query$
    WITH search AS NOT MATERIALIZED(SELECT ST_Transform(ST_MakeEnvelope(35.9,52.8,38.7,54.9,4326),3857) bounds),
    native_rows AS MATERIALIZED(
      SELECT t.* FROM %I.planet_osm_polygon t CROSS JOIN search s
      WHERE t.way && ST_Envelope(s.bounds) AND t.overview='yes' AND %s
        AND %s LIMIT 20001),
    counted AS MATERIALIZED(SELECT count(*) n FROM native_rows),
    matched AS MATERIALIZED(
      SELECT t.id, ST_AsBinary(ST_Transform(ST_SimplifyPreserveTopology(t.way,60),4326),'NDR') AS wkb,
        (SELECT to_jsonb(p.*)::text FROM (SELECT t.id,t.kind,t.category,t.tags,t.name,t.overview,t.label_priority) p) AS props
      FROM native_rows t CROSS JOIN counted WHERE counted.n<20001)
  $query$,:'schema',filter,predicate) AS sql
  FROM predicates CROSS JOIN layers
), commands AS (
  SELECT threshold,mode,layer,round,
      format('SELECT %L','COARSE_PLAN '||layer||' '||threshold||' '||round||' '||mode) AS label,
      'EXPLAIN (ANALYZE, BUFFERS, TIMING OFF, SUMMARY ON) '||sql||' SELECT count(*),sum(octet_length(wkb)+octet_length(props)) FROM matched' AS command
  FROM queries CROSS JOIN generate_series(1,3) round
  UNION ALL
  SELECT threshold,mode,layer,4,format('SELECT %L','COARSE_DIGEST '||layer||' '||threshold||' '||mode),
    sql||format(' SELECT %L,%L,%L,%L,count(*),COALESCE(md5(string_agg(id||'':''||md5(wkb)||'':''||md5(props),'','' ORDER BY id,md5(wkb),md5(props))),''empty'') FROM matched','COARSE_ROWS',layer,threshold,mode)
  FROM queries
)
SELECT label,command FROM commands
ORDER BY layer,threshold,round,CASE WHEN round=2 THEN mode='legacy' ELSE mode='single_box' END
\gexec
ROLLBACK;
