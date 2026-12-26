-- Read-only counts against the actual three-table regional contract. The
-- expected categories mirror the runtime catalog and the smoke verifies
-- equality; a zero is evidence of absence, never an invented feature.
BEGIN READ ONLY;
WITH expected(layer,geom,kind,category) AS (VALUES
 ('admin-boundaries','line','boundary','10'),
 ('admin-boundaries','line','boundary','11'),
 ('admin-boundaries','line','boundary','2'),
 ('admin-boundaries','line','boundary','3'),
 ('admin-boundaries','line','boundary','4'),
 ('admin-boundaries','line','boundary','5'),
 ('admin-boundaries','line','boundary','6'),
 ('admin-boundaries','line','boundary','7'),
 ('admin-boundaries','line','boundary','8'),
 ('admin-boundaries','line','boundary','9'),
 ('forest','area','green','forest'),
 ('forest','area','green','heath'),
 ('forest','area','green','scrub'),
 ('forest','area','green','wood'),
 ('green','area','green','garden'),
 ('green','area','green','golf_course'),
 ('green','area','green','grass'),
 ('green','area','green','grassland'),
 ('green','area','green','meadow'),
 ('green','area','green','nature_reserve'),
 ('green','area','green','orchard'),
 ('green','area','green','park'),
 ('green','area','green','recreation_ground'),
 ('green','area','green','shrubbery'),
 ('landuse','area','landuse','allotments'),
 ('landuse','area','landuse','cemetery'),
 ('landuse','area','landuse','civic'),
 ('landuse','area','landuse','commercial'),
 ('landuse','area','landuse','education'),
 ('landuse','area','landuse','farmland'),
 ('landuse','area','landuse','farmyard'),
 ('landuse','area','landuse','industrial'),
 ('landuse','area','landuse','institutional'),
 ('landuse','area','landuse','plant_nursery'),
 ('landuse','area','landuse','religious'),
 ('landuse','area','landuse','residential'),
 ('landuse','area','landuse','retail'),
 ('landuse','area','landuse','vineyard'),
 ('major-roads','line','road','motorway'),
 ('major-roads','line','road','motorway_link'),
 ('major-roads','line','road','primary'),
 ('major-roads','line','road','primary_link'),
 ('major-roads','line','road','trunk'),
 ('major-roads','line','road','trunk_link'),
 ('minor-roads','line','road','construction'),
 ('minor-roads','line','road','living_street'),
 ('minor-roads','line','road','raceway'),
 ('minor-roads','line','road','residential'),
 ('minor-roads','line','road','service'),
 ('minor-roads','line','road','unclassified'),
 ('misc-lines','line','leisure','platform'),
 ('misc-lines','line','leisure','track'),
 ('misc-lines','line','leisure','tree_row'),
 ('misc-lines','line','natural','platform'),
 ('misc-lines','line','natural','track'),
 ('misc-lines','line','natural','tree_row'),
 ('misc-lines','line','public_transport','platform'),
 ('misc-lines','line','public_transport','track'),
 ('misc-lines','line','public_transport','tree_row'),
 ('natural-areas','area','natural','bare_rock'),
 ('natural-areas','area','natural','beach'),
 ('natural-areas','area','natural','glacier'),
 ('natural-areas','area','natural','sand'),
 ('natural-areas','area','natural','scree'),
 ('natural-areas','area','natural','shingle'),
 ('other-areas','area','amenity','clinic'),
 ('other-areas','area','amenity','college'),
 ('other-areas','area','amenity','community_centre'),
 ('other-areas','area','amenity','hospital'),
 ('other-areas','area','amenity','library'),
 ('other-areas','area','amenity','marketplace'),
 ('other-areas','area','amenity','playground'),
 ('other-areas','area','amenity','school'),
 ('other-areas','area','amenity','sports_centre'),
 ('other-areas','area','amenity','stadium'),
 ('other-areas','area','amenity','university'),
 ('other-areas','area','leisure','clinic'),
 ('other-areas','area','leisure','college'),
 ('other-areas','area','leisure','community_centre'),
 ('other-areas','area','leisure','hospital'),
 ('other-areas','area','leisure','library'),
 ('other-areas','area','leisure','marketplace'),
 ('other-areas','area','leisure','playground'),
 ('other-areas','area','leisure','school'),
 ('other-areas','area','leisure','sports_centre'),
 ('other-areas','area','leisure','stadium'),
 ('other-areas','area','leisure','university'),
 ('paths','line','road','corridor'),
 ('paths','line','road','cycleway'),
 ('paths','line','road','footway'),
 ('paths','line','road','path'),
 ('paths','line','road','pedestrian'),
 ('paths','line','road','steps'),
 ('paths','line','road','track'),
 ('railways','line','rail','abandoned'),
 ('railways','line','rail','construction'),
 ('railways','line','rail','disused'),
 ('railways','line','rail','funicular'),
 ('railways','line','rail','light_rail'),
 ('railways','line','rail','monorail'),
 ('railways','line','rail','narrow_gauge'),
 ('railways','line','rail','rail'),
 ('railways','line','rail','subway'),
 ('railways','line','rail','tram'),
 ('secondary-roads','line','road','secondary'),
 ('secondary-roads','line','road','secondary_link'),
 ('secondary-roads','line','road','tertiary'),
 ('secondary-roads','line','road','tertiary_link')
), area_counts AS (
 SELECT kind,category,count(*) n FROM :"schema".planet_osm_polygon
 WHERE (kind,category) IN (SELECT kind,category FROM expected WHERE geom='area') GROUP BY kind,category
), line_counts AS (
 SELECT kind,category,count(*) n FROM :"schema".planet_osm_line
 WHERE (kind,category) IN (SELECT kind,category FROM expected WHERE geom='line' AND layer<>'admin-boundaries') GROUP BY kind,category
), boundary_counts AS (
 SELECT kind,tags->>'admin_level' AS category,count(*) n FROM :"schema".planet_osm_line
 WHERE kind='boundary' AND tags->>'admin_level' IN (SELECT category FROM expected WHERE layer='admin-boundaries') GROUP BY kind,tags->>'admin_level'
), tally AS (
 SELECT e.layer,e.category,sum(coalesce(a.n,l.n,b.n,0)) AS count FROM expected e
 LEFT JOIN area_counts a ON e.geom='area' AND e.kind=a.kind AND e.category=a.category
 LEFT JOIN line_counts l ON e.geom='line' AND e.layer<>'admin-boundaries' AND e.kind=l.kind AND e.category=l.category
 LEFT JOIN boundary_counts b ON e.layer='admin-boundaries' AND e.kind=b.kind AND e.category=b.category GROUP BY e.layer,e.category
), area_sites AS (
 SELECT DISTINCT ON (e.layer) e.layer,p.category,p.way FROM :"schema".planet_osm_polygon p JOIN expected e ON e.geom='area' AND e.kind=p.kind AND e.category=p.category
 WHERE ST_NPoints(p.way)<1200 AND ST_Area(p.way) BETWEEN 2000 AND 5000000
 ORDER BY e.layer,ST_Area(p.way) DESC,p.id
), hatch_expected(layer,category) AS (VALUES ('preset-surface-orchard','orchard'),('preset-surface-scrub','scrub'),('preset-surface-scrub','heath'),('preset-surface-sand','sand'),('preset-surface-sand','beach')),
 hatch_sites AS (
 SELECT DISTINCT ON (e.layer) e.layer,p.category,p.way FROM :"schema".planet_osm_polygon p JOIN hatch_expected e ON e.category=p.category
 WHERE p.kind IN ('green','natural') AND ST_NPoints(p.way)<1200 AND ST_Area(p.way) BETWEEN 2000 AND 5000000
 ORDER BY e.layer,ST_Area(p.way) DESC,p.id
), line_sites AS (
 SELECT DISTINCT ON (e.layer) e.layer,e.category,g.geom AS way FROM :"schema".planet_osm_line p
 JOIN expected e ON e.geom='line' AND e.kind=p.kind AND e.category=CASE WHEN e.layer='admin-boundaries' THEN p.tags->>'admin_level' ELSE p.category END
 CROSS JOIN LATERAL ST_Dump(p.way) g
 WHERE ST_NPoints(g.geom)<500 AND ST_Length(g.geom) BETWEEN 100 AND 5000
 ORDER BY e.layer,ST_Length(g.geom) DESC,p.id
), representatives AS (
 SELECT layer,category,ST_PointOnSurface(way) AS center FROM area_sites UNION ALL
 SELECT layer,category,ST_PointOnSurface(way) FROM hatch_sites UNION ALL
 SELECT layer,category,ST_LineInterpolatePoint(way,.5) FROM line_sites
)
SELECT json_build_object('counts',(SELECT json_agg(json_build_object('layer',layer,'category',category,'count',count) ORDER BY layer,category) FROM tally),
 'samples',(SELECT coalesce(json_agg(json_build_object('layer',layer,'category',category,'center',json_build_array(ST_X(center),ST_Y(center))) ORDER BY layer),'[]'::json) FROM representatives));
COMMIT;
