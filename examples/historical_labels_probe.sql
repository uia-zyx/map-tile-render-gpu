-- Only source data; no DDL, mutation, generated names or guessed elevations.
BEGIN READ ONLY;
SELECT json_build_object(
 'waterways',(SELECT json_object_agg(category, json_build_object('total',total,'named',named)) FROM
   (SELECT category,count(*) total,count(*) FILTER (WHERE NULLIF(tags->>'name','') IS NOT NULL) named
    FROM :"schema".planet_osm_line WHERE kind='waterway' GROUP BY category) q),
 'water',(SELECT json_object_agg(category, json_build_object('total',total,'named',named)) FROM
   (SELECT category,count(*) total,count(*) FILTER (WHERE NULLIF(name,'') IS NOT NULL) named
    FROM :"schema".planet_osm_polygon WHERE kind='water' GROUP BY category) q),
 'settlements',(SELECT json_object_agg(category,json_build_object('total',total,'named',named)) FROM
   (SELECT category,count(*) total,count(*) FILTER(WHERE NULLIF(name,'') IS NOT NULL) named
    FROM :"schema".planet_osm_point WHERE kind='place' GROUP BY category) q),
 'line_fallback_without_default_name',(SELECT count(*) FROM :"schema".planet_osm_line WHERE kind='waterway' AND name<>'' AND NULLIF(tags->>'name','') IS NULL),
 'actual_named_river',(SELECT json_build_object('name',name,'center',json_build_array(ST_X(mid),ST_Y(mid)),'length_m',length_m)
   FROM (SELECT tags->>'name' AS name,ST_LineInterpolatePoint(g.geom,0.5) AS mid,ST_Length(g.geom) AS length_m
         FROM :"schema".planet_osm_line l CROSS JOIN LATERAL ST_Dump(l.way) AS g
         WHERE l.kind='waterway' AND l.category='river' AND NULLIF(tags->>'name','') IS NOT NULL
         ORDER BY ST_Length(g.geom) DESC LIMIT 1) q),
 'actual_named_road_candidates',(SELECT json_agg(json_build_object('id',id,'name',name,'center',json_build_array(ST_X(mid),ST_Y(mid)),'length_m',length_m,'bend_deg',bend_deg))
   FROM (SELECT id,name,mid,length_m,abs(degrees(atan2(sin(turn),cos(turn)))) bend_deg
         FROM (SELECT id,name,mid,length_m,ST_Azimuth(a,mid)-ST_Azimuth(mid,b) turn
               FROM (SELECT l.id::text id,l.tags->>'name' AS name,ST_LineInterpolatePoint(g.geom,0.5) mid,
                            ST_LineInterpolatePoint(g.geom,greatest(0.,0.5-30/NULLIF(ST_Length(g.geom),0))) a,
                            ST_LineInterpolatePoint(g.geom,least(1.,0.5+30/NULLIF(ST_Length(g.geom),0))) b,
                            ST_Length(g.geom) length_m
                     FROM :"schema".planet_osm_line l CROSS JOIN LATERAL ST_Dump(l.way) AS g
                     WHERE l.kind='road' AND l.category IN ('residential','unclassified','living_street','service')
                       AND NULLIF(l.tags->>'name','') IS NOT NULL AND NULLIF(l.tags->>'ref','') IS NULL
                       AND length(l.tags->>'name') BETWEEN 5 AND 30
                       AND ST_Length(g.geom) BETWEEN 160 AND 480 AND ST_NPoints(g.geom)>=4) p) t
         WHERE abs(degrees(atan2(sin(turn),cos(turn)))) BETWEEN 8 AND 35
         ORDER BY abs(abs(degrees(atan2(sin(turn),cos(turn))))-22),id LIMIT 8) q)
);
COMMIT;
