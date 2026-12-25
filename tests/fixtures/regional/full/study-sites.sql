WITH urban AS (
  SELECT DISTINCT ON (q.tags->>'map:quarter_class')
    q.tags->>'map:quarter_class' AS cls,coalesce(nullif(q.name,''),q.id) AS name,
    CASE WHEN r.category IN ('motorway','trunk','primary') THEN 'major-roads' ELSE 'secondary-roads' END AS layer,
    ST_LineInterpolatePoint(r.segment,0.5) AS geom
  FROM map_region.areas q
  CROSS JOIN LATERAL (
    SELECT l.category,p.geom AS segment
    FROM map_region.lines l CROSS JOIN LATERAL ST_Dump(ST_CollectionExtract(ST_Intersection(l.geom,q.geom),2)) p
    WHERE l.kind='road' AND l.category IN ('motorway','trunk','primary','secondary','tertiary')
      AND l.geom && q.geom AND ST_Length(p.geom)>150
    ORDER BY ST_Length(p.geom) DESC LIMIT 1
  ) r
  WHERE q.kind='landuse' AND q.tags->>'map:quarter_class' IN ('noncombustible','urban_type')
  ORDER BY q.tags->>'map:quarter_class',ST_Length(r.segment) DESC,q.id
), rural AS (
  SELECT 'rural'::text AS cls,coalesce(nullif(q.name,''),q.id) AS name,
    'rural-settlement'::text AS layer,ST_PointOnSurface(b.geom) AS geom
  FROM map_region.areas q CROSS JOIN LATERAL (
    SELECT geom FROM map_region.areas a
    WHERE a.kind='building' AND a.geom && q.geom AND ST_Covers(q.geom,a.geom)
    ORDER BY a.id LIMIT 1
  ) b
  WHERE q.kind IN ('place','boundary') AND q.tags->>'place' IN ('village','hamlet')
  ORDER BY q.id LIMIT 1
), orange AS (
  -- Even if no major road crosses the rare orange class, show the
  -- largest actual material-evidence quarter, not a fictional street.
  SELECT 'noncombustible'::text AS cls,coalesce(nullif(q.name,''),q.id) AS name,
    'landuse'::text AS layer,ST_PointOnSurface(q.geom) AS geom
  FROM map_region.areas q
  WHERE q.kind='landuse' AND q.tags->>'map:quarter_class'='noncombustible'
  ORDER BY ST_Area(q.geom) DESC,q.id LIMIT 1
), selected AS (SELECT * FROM urban UNION ALL SELECT * FROM rural UNION ALL SELECT * FROM orange)
SELECT coalesce(json_agg(json_build_object('class',cls,'name',name,'layer',layer,
    'lon',ST_X(ST_Transform(geom,4326)),'lat',ST_Y(ST_Transform(geom,4326))) ORDER BY cls),'[]') FROM selected;
