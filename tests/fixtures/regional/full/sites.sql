WITH city AS (
  SELECT name,geom FROM map_region.points WHERE kind='place' AND category='city' AND name='Тула' LIMIT 1
), village AS (
  SELECT p.name,ST_PointOnSurface(b.geom) AS geom FROM map_region.points p
  CROSS JOIN LATERAL (SELECT geom FROM map_region.areas a WHERE a.kind='building' AND ST_DWithin(a.geom,p.geom,400) ORDER BY a.geom<->p.geom LIMIT 1) b
  WHERE p.kind='place' AND p.category IN ('village','hamlet') AND p.name<>'' AND ST_DWithin(p.geom,(SELECT geom FROM city),50000)
  ORDER BY p.geom<->(SELECT geom FROM city) LIMIT 1
), sites AS (SELECT 0 AS i,* FROM city UNION ALL SELECT 1,* FROM village)
SELECT json_agg(json_build_object('name',name,'lon',ST_X(ST_Transform(geom,4326)),'lat',ST_Y(ST_Transform(geom,4326))) ORDER BY i) FROM sites;
