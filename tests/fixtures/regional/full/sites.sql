WITH city AS (
  SELECT name,way FROM map_region.planet_osm_point WHERE kind='place' AND category='city' AND name='Тула' LIMIT 1
), village AS (
  SELECT p.name,ST_PointOnSurface(b.way) AS way FROM map_region.planet_osm_point p
  CROSS JOIN LATERAL (SELECT way FROM map_region.planet_osm_polygon a WHERE a.kind='building' AND ST_DWithin(a.way,p.way,400) ORDER BY a.way<->p.way LIMIT 1) b
  WHERE p.kind='place' AND p.category IN ('village','hamlet') AND p.name<>'' AND ST_DWithin(p.way,(SELECT way FROM city),50000)
  ORDER BY p.way<->(SELECT way FROM city) LIMIT 1
), sites AS (SELECT 0 AS i,* FROM city UNION ALL SELECT 1,* FROM village)
SELECT json_agg(json_build_object('name',name,'lon',ST_X(ST_Transform(way,4326)),'lat',ST_Y(ST_Transform(way,4326))) ORDER BY i) FROM sites;
