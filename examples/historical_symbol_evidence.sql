-- Read only. Count actually imported node tags, never infer a point from a
-- polygon or line or a name. The fixture's selected coordinates only feed
-- ephemeral render requests; no source rows are copied into the repository.
WITH rules(class,k,v) AS (VALUES
 ('worship','amenity','place_of_worship'),('worship','building','church'),
 ('rail-station','railway','station'),('rail-station','railway','halt'),
 ('well','man_made','water_well'),('spring','natural','spring'),
 ('water-tower','man_made','water_tower'),('hospital','amenity','hospital'),('hospital','amenity','clinic'),
 ('cemetery','landuse','cemetery'),('cemetery','amenity','grave_yard'),
 ('monument','historic','monument'),('monument','historic','memorial'),
 ('school','amenity','school'),('museum','tourism','museum'),('museum','amenity','library'),
 ('stop','highway','bus_stop'),('stop','railway','tram_stop'),('stop','public_transport','stop_position'),('stop','public_transport','platform'),
 ('crossing','railway','level_crossing'),('survey','man_made','survey_point'),
 ('bench','amenity','bench'),('tree','natural','tree')
), matches AS (
 SELECT DISTINCT ON (p.id) r.class,p.id,p.way,p.category,
 CASE WHEN p.kind='natural' AND p.category='tree' THEN 'trees'
      WHEN p.category IN ('church','place_of_worship','station','halt','water_well','spring','water_tower','hospital','clinic','cemetery','monument','memorial','school','museum','library','bench','level_crossing') AND p.kind<>'place' THEN 'poi'
      WHEN p.category IN ('bus_stop','tram_stop','stop_position','platform','grave_yard') AND p.kind IN ('amenity','tourism','shop','office','healthcare','emergency','historic','leisure','public_transport','transport') THEN 'local-poi'
      WHEN p.category='survey_point' AND p.kind='man_made' THEN 'detail-points'
      END AS layer
 FROM :"schema".planet_osm_point p
 JOIN rules r ON p.tags->>r.k=r.v
 WHERE COALESCE(p.tags->>'military','') IN ('','no')
 AND COALESCE(p.tags->>'building','') NOT IN ('military','bunker')
 AND COALESCE(p.tags->>'landuse','')<>'military'
 AND COALESCE(p.tags->>'amenity','')<>'military'
 AND COALESCE(p.tags->>'man_made','') NOT IN ('military','bunker')
 ORDER BY p.id,array_position(ARRAY['worship','rail-station','well','spring','water-tower','hospital','cemetery','monument','school','museum','stop','crossing','survey','bench','tree'],r.class)
), ranked AS (
 SELECT *,row_number() OVER (PARTITION BY class ORDER BY id) AS rn FROM matches WHERE layer IS NOT NULL
), grouped AS (
 SELECT class,count(*) AS count,
 jsonb_agg(jsonb_build_object('id',id,'layer',layer,'category',category,'xy',jsonb_build_array(ST_X(way),ST_Y(way))) ORDER BY rn) FILTER(WHERE rn=1) AS sample
 FROM ranked GROUP BY class
)
SELECT COALESCE(jsonb_agg(jsonb_build_object('class',q.class,'count',COALESCE(g.count,0),'sample',g.sample) ORDER BY q.class),'[]'::jsonb)
FROM (SELECT DISTINCT class FROM rules) q LEFT JOIN grouped g USING(class);
