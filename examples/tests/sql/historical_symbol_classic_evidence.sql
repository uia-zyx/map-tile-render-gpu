-- Genuine classic default.style scalar tags; no Flex category/kind fields. Read-only.
WITH rules(class,k,v) AS (VALUES
 ('worship','amenity','place_of_worship'),('worship','building','church'),
 ('rail-station','railway','station'),('rail-station','railway','halt'),
 ('well','man_made','water_well'),('spring','natural','spring'),
 ('water-tower','man_made','water_tower'),('hospital','amenity','hospital'),('hospital','amenity','clinic'),
 ('cemetery','landuse','cemetery'),('cemetery','amenity','grave_yard'),
 ('monument','historic','monument'),('monument','historic','memorial'),
 ('school','amenity','school'),('museum','tourism','museum'),('museum','amenity','library'),
 ('stop','highway','bus_stop'),('stop','railway','tram_stop'),
 ('crossing','railway','level_crossing'),('survey','man_made','survey_point'),
 ('bench','amenity','bench'),('tree','natural','tree')
), matches AS (
 SELECT DISTINCT ON (p.osm_id) r.class,p.osm_id AS id,p.way,
 CASE WHEN p.natural='tree' THEN 'trees' ELSE 'poi' END AS layer
 FROM classic_fixture.planet_osm_point p
 JOIN rules r ON to_jsonb(p)->>r.k=r.v
 WHERE COALESCE(to_jsonb(p.tags)->>'military','') IN ('','no')
 AND COALESCE(p.building,'') NOT IN ('military','bunker')
 AND COALESCE(p.landuse,'')<>'military'
 AND COALESCE(p.amenity,'')<>'military'
 AND COALESCE(p.man_made,'') NOT IN ('military','bunker')
 ORDER BY p.osm_id,array_position(ARRAY['worship','rail-station','well','spring','water-tower','hospital','cemetery','monument','school','museum','stop','crossing','survey','bench','tree'],r.class)
), ranked AS (
 SELECT *,row_number() OVER (PARTITION BY class ORDER BY id) AS rn FROM matches
), grouped AS (
 SELECT class,count(*) AS count,
 jsonb_agg(jsonb_build_object('id',id,'layer',layer,'xy',jsonb_build_array(ST_X(way),ST_Y(way))) ORDER BY rn) FILTER(WHERE rn=1) AS sample
 FROM ranked GROUP BY class
)
SELECT COALESCE(jsonb_agg(jsonb_build_object('class',q.class,'count',COALESCE(g.count,0),'sample',g.sample) ORDER BY q.class),'[]'::jsonb)
FROM (SELECT DISTINCT class FROM rules) q LEFT JOIN grouped g USING(class);
