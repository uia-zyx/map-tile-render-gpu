WITH urban AS (
  SELECT DISTINCT ON (q.tags->>'map:quarter_class')
    q.tags->>'map:quarter_class' AS cls,coalesce(nullif(q.name,''),q.id) AS name,
    CASE WHEN r.category IN ('motorway','trunk','primary') THEN 'major-roads' ELSE 'secondary-roads' END AS layer,
    ST_LineInterpolatePoint(r.segment,0.5) AS way
  FROM map_region.planet_osm_polygon q
  CROSS JOIN LATERAL (
    SELECT l.category,p.geom AS segment
    FROM map_region.planet_osm_line l CROSS JOIN LATERAL ST_Dump(ST_CollectionExtract(ST_Intersection(l.way,q.way),2)) p
    WHERE l.kind='road' AND l.category IN ('motorway','trunk','primary','secondary','tertiary')
      AND l.way && q.way AND ST_Length(p.geom)>150
    ORDER BY ST_Length(p.geom) DESC LIMIT 1
  ) r
  WHERE q.kind='landuse' AND q.tags->>'map:quarter_class' IN ('noncombustible','urban_type')
  ORDER BY q.tags->>'map:quarter_class',ST_Length(r.segment) DESC,q.id
), rural AS (
  SELECT 'rural'::text AS cls,coalesce(nullif(q.name,''),q.id) AS name,
    'rural-settlement'::text AS layer,ST_PointOnSurface(b.way) AS way
  FROM map_region.planet_osm_polygon q CROSS JOIN LATERAL (
    SELECT way FROM map_region.planet_osm_polygon a
    WHERE a.kind='building' AND a.way && q.way AND ST_Covers(q.way,a.way)
    ORDER BY a.id LIMIT 1
  ) b
  WHERE q.kind IN ('place','boundary') AND q.tags->>'place' IN ('village','hamlet')
  ORDER BY q.id LIMIT 1
), orange AS (
  -- Even if no major road crosses the rare orange class, show the
  -- largest actual material-evidence quarter, not a fictional street.
  SELECT 'noncombustible'::text AS cls,coalesce(nullif(q.name,''),q.id) AS name,
    'landuse'::text AS layer,ST_PointOnSurface(q.way) AS way
  FROM map_region.planet_osm_polygon q
  WHERE q.kind='landuse' AND q.tags->>'map:quarter_class'='noncombustible'
  ORDER BY ST_Area(q.way) DESC,q.id LIMIT 1
), selected AS (SELECT * FROM urban UNION ALL SELECT * FROM rural UNION ALL SELECT * FROM orange)
SELECT coalesce(json_agg(json_build_object('class',cls,'name',name,'layer',layer,
    'lon',ST_X(ST_Transform(way,4326)),'lat',ST_Y(ST_Transform(way,4326))) ORDER BY cls),'[]') FROM selected;
