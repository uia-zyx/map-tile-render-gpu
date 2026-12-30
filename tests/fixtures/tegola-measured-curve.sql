SET jit=off;
CREATE TEMP TABLE curve_line(id text PRIMARY KEY,name text NOT NULL,geom geometry(LineString,3857) NOT NULL);
WITH p(ord,x,y) AS(VALUES (0,-2200,100),(1,-1200,110),(2,-400,120),(3,100,128),(4,180,134),(5,224,148),(6,256,166),(7,288,182),(8,340,190),(9,420,196),(10,1000,200),(11,2700,210)),
box AS(SELECT ST_TileEnvelope(22,1280255,1280128) e),
points AS(SELECT p.*,ST_SetSRID(ST_MakePoint(ST_XMin(e)+x*(ST_XMax(e)-ST_XMin(e))/256.0,ST_YMax(e)-y*(ST_YMax(e)-ST_YMin(e))/256.0),3857) pt FROM p CROSS JOIN box)
INSERT INTO curve_line SELECT 'bend-river','Северная река نهر',ST_MakeLine(pt ORDER BY ord) FROM points;
SELECT 'ORACLE|'||jsonb_build_object('type','FeatureCollection','features',jsonb_agg(jsonb_build_object('type','Feature','properties',jsonb_build_object('name',name),'geometry',ST_AsGeoJSON(ST_Transform(geom,4326),15,0)::jsonb)))::text FROM curve_line;
WITH q AS MATERIALIZED (SELECT q.* FROM (
WITH bounds AS MATERIALIZED (
 SELECT ST_TileEnvelope(17,40007,40004) AS tile,
        ST_Expand(ST_TileEnvelope(17,40007,40004),((ST_XMax(ST_TileEnvelope(17,40007,40004))-ST_XMin(ST_TileEnvelope(17,40007,40004)))/256.0)*64) AS frame,
        (ST_XMax(ST_TileEnvelope(17,40007,40004))-ST_XMin(ST_TileEnvelope(17,40007,40004)))/4096.0 AS grid
), raw AS MATERIALIZED (
 SELECT md5((t.id)::text) AS source_key,t.geom AS original, t.name AS "name"
 FROM pg_temp.curve_line AS t CROSS JOIN bounds AS b WHERE (t.geom && b.frame)
)
SELECT CASE WHEN GeometryType(v.encoded)='LINESTRING' THEN v.encoded ELSE ST_MakeLine(ST_MakePoint(0,0),ST_MakePoint(1,0)) END AS geom,
 CASE WHEN r.source_key IS NOT NULL AND v.total_m>0 AND v.total_m<=1e9
       AND cardinality(v.measures) BETWEEN 2 AND 96 AND v.expected_xy=v.actual_xy
       AND octet_length(v.payload)=12*cardinality(v.measures)
       AND GeometryType(v.encoded)='LINESTRING'
      THEN 'rmsm1:'||replace(encode(decode(r.source_key,'hex')||int4send(v.part::integer)||int4send(v.sequence::integer)
        ||float8send(v.total_m)||int2send(cardinality(v.measures)::smallint)||v.payload,'base64'),chr(10),'')
      ELSE NULL END AS "__rms_line_measure", r."name"
FROM raw AS r CROSS JOIN bounds AS b CROSS JOIN LATERAL (
 WITH clean_parts AS MATERIALIZED (
  SELECT COALESCE(d.path[1],0) AS part,ST_RemoveRepeatedPoints(d.geom,0) AS original
  FROM ST_Dump(r.original) AS d
 ), parts AS MATERIALIZED (
  SELECT p.part,ST_AddMeasure(p.original,0,ST_Length(p.original)) AS measured,
         ST_Length(p.original) AS total_m,p.original @ b.frame AS inside
  FROM clean_parts AS p WHERE ST_Length(p.original)>0
 ), segments AS MATERIALIZED (
  SELECT p.part,p.total_m,d.path[1] AS seg_i,ST_Force2D(d.geom) AS segment,
         ST_M(ST_StartPoint(d.geom)) AS base_m,ST_M(ST_EndPoint(d.geom))-ST_M(ST_StartPoint(d.geom)) AS len
  FROM parts AS p CROSS JOIN LATERAL ST_DumpSegments(p.measured) AS d WHERE NOT p.inside
 ), measured AS (
  SELECT s.*,row_number() OVER(PARTITION BY part ORDER BY seg_i) AS positive_i
  FROM segments AS s WHERE len>0
 ), intersected AS MATERIALIZED (
  SELECT m.*,ST_Intersection(m.segment,b.frame) AS piece
  FROM measured AS m WHERE m.segment && b.frame
 ), locations AS MATERIALIZED (
  SELECT i.*,ST_LineLocatePoint(i.segment,ST_StartPoint(i.piece)) AS a,
         ST_LineLocatePoint(i.segment,ST_EndPoint(i.piece)) AS z
  FROM intersected AS i WHERE GeometryType(i.piece)='LINESTRING' AND ST_Length(i.piece)>0
 ), oriented AS MATERIALIZED (
  SELECT l.*,least(a,z) AS lo,greatest(a,z) AS hi,
         ST_LineInterpolatePoint(segment,least(a,z)) AS first_p,
         ST_LineInterpolatePoint(segment,greatest(a,z)) AS last_p
  FROM locations AS l
 ), split AS (
  SELECT o.*,CASE WHEN lag(positive_i) OVER w=positive_i-1 AND lag(hi) OVER w=1.0 AND lo=0.0 THEN 0 ELSE 1 END AS begins
  FROM oriented AS o WINDOW w AS(PARTITION BY part ORDER BY seg_i)
 ), numbered AS MATERIALIZED (
  SELECT s.*,sum(begins) OVER(PARTITION BY part ORDER BY seg_i ROWS UNBOUNDED PRECEDING)-1 AS sequence
  FROM split AS s
 ), vertices AS (
  SELECT part,sequence,total_m,2*positive_i AS ord,first_p AS point,base_m+lo*len AS measure FROM numbered WHERE begins=1
  UNION ALL
  SELECT part,sequence,total_m,2*positive_i+1,last_p,base_m+hi*len FROM numbered
 ), fragments AS (
  SELECT part,sequence,total_m,ST_MakeLine(point ORDER BY ord) AS path,array_agg(measure ORDER BY ord) AS measures
  FROM vertices GROUP BY part,sequence,total_m
  UNION ALL
  SELECT p.part,0::bigint,p.total_m,ST_Force2D(p.measured),
         (SELECT array_agg(ST_M(d.geom) ORDER BY d.path) FROM ST_DumpPoints(p.measured) AS d)
  FROM parts AS p WHERE p.inside
 ), snapped AS MATERIALIZED (
  SELECT f.*,ST_AsMVTGeom(path,b.tile,4096,1024,false) AS encoded,
         (SELECT string_agg(int2send(round((ST_X(d.geom)-ST_XMin(b.tile))/b.grid)::smallint)
                   ||int2send(round((ST_YMax(b.tile)-ST_Y(d.geom))/b.grid)::smallint),''::bytea ORDER BY d.path)
          FROM ST_DumpPoints(f.path) AS d) AS expected_xy
  FROM fragments AS f
 )
 SELECT s.*,p.actual_xy,p.payload
 FROM snapped AS s CROSS JOIN LATERAL (
  SELECT string_agg(int2send(ST_X(d.geom)::smallint)||int2send(ST_Y(d.geom)::smallint),''::bytea ORDER BY d.path) AS actual_xy,
         string_agg(float8send(s.measures[d.path[1]])||int2send(ST_X(d.geom)::smallint)||int2send(ST_Y(d.geom)::smallint),''::bytea ORDER BY d.path) AS payload
  FROM ST_DumpPoints(s.encoded) AS d
 ) AS p
) AS v
ORDER BY r.source_key,v.part,v.sequence
) AS q WHERE ST_TileEnvelope(17,40007,40004) IS NOT NULL
) SELECT 'PBF|17/40007/40004|'||count(*)||'|'||count("__rms_line_measure")||'|'||encode(ST_AsMVT(q,'paths',4096,'geom'),'hex') FROM q;
WITH q AS MATERIALIZED (SELECT q.* FROM (
WITH bounds AS MATERIALIZED (
 SELECT ST_TileEnvelope(17,40008,40004) AS tile,
        ST_Expand(ST_TileEnvelope(17,40008,40004),((ST_XMax(ST_TileEnvelope(17,40008,40004))-ST_XMin(ST_TileEnvelope(17,40008,40004)))/256.0)*64) AS frame,
        (ST_XMax(ST_TileEnvelope(17,40008,40004))-ST_XMin(ST_TileEnvelope(17,40008,40004)))/4096.0 AS grid
), raw AS MATERIALIZED (
 SELECT md5((t.id)::text) AS source_key,t.geom AS original, t.name AS "name"
 FROM pg_temp.curve_line AS t CROSS JOIN bounds AS b WHERE (t.geom && b.frame)
)
SELECT CASE WHEN GeometryType(v.encoded)='LINESTRING' THEN v.encoded ELSE ST_MakeLine(ST_MakePoint(0,0),ST_MakePoint(1,0)) END AS geom,
 CASE WHEN r.source_key IS NOT NULL AND v.total_m>0 AND v.total_m<=1e9
       AND cardinality(v.measures) BETWEEN 2 AND 96 AND v.expected_xy=v.actual_xy
       AND octet_length(v.payload)=12*cardinality(v.measures)
       AND GeometryType(v.encoded)='LINESTRING'
      THEN 'rmsm1:'||replace(encode(decode(r.source_key,'hex')||int4send(v.part::integer)||int4send(v.sequence::integer)
        ||float8send(v.total_m)||int2send(cardinality(v.measures)::smallint)||v.payload,'base64'),chr(10),'')
      ELSE NULL END AS "__rms_line_measure", r."name"
FROM raw AS r CROSS JOIN bounds AS b CROSS JOIN LATERAL (
 WITH clean_parts AS MATERIALIZED (
  SELECT COALESCE(d.path[1],0) AS part,ST_RemoveRepeatedPoints(d.geom,0) AS original
  FROM ST_Dump(r.original) AS d
 ), parts AS MATERIALIZED (
  SELECT p.part,ST_AddMeasure(p.original,0,ST_Length(p.original)) AS measured,
         ST_Length(p.original) AS total_m,p.original @ b.frame AS inside
  FROM clean_parts AS p WHERE ST_Length(p.original)>0
 ), segments AS MATERIALIZED (
  SELECT p.part,p.total_m,d.path[1] AS seg_i,ST_Force2D(d.geom) AS segment,
         ST_M(ST_StartPoint(d.geom)) AS base_m,ST_M(ST_EndPoint(d.geom))-ST_M(ST_StartPoint(d.geom)) AS len
  FROM parts AS p CROSS JOIN LATERAL ST_DumpSegments(p.measured) AS d WHERE NOT p.inside
 ), measured AS (
  SELECT s.*,row_number() OVER(PARTITION BY part ORDER BY seg_i) AS positive_i
  FROM segments AS s WHERE len>0
 ), intersected AS MATERIALIZED (
  SELECT m.*,ST_Intersection(m.segment,b.frame) AS piece
  FROM measured AS m WHERE m.segment && b.frame
 ), locations AS MATERIALIZED (
  SELECT i.*,ST_LineLocatePoint(i.segment,ST_StartPoint(i.piece)) AS a,
         ST_LineLocatePoint(i.segment,ST_EndPoint(i.piece)) AS z
  FROM intersected AS i WHERE GeometryType(i.piece)='LINESTRING' AND ST_Length(i.piece)>0
 ), oriented AS MATERIALIZED (
  SELECT l.*,least(a,z) AS lo,greatest(a,z) AS hi,
         ST_LineInterpolatePoint(segment,least(a,z)) AS first_p,
         ST_LineInterpolatePoint(segment,greatest(a,z)) AS last_p
  FROM locations AS l
 ), split AS (
  SELECT o.*,CASE WHEN lag(positive_i) OVER w=positive_i-1 AND lag(hi) OVER w=1.0 AND lo=0.0 THEN 0 ELSE 1 END AS begins
  FROM oriented AS o WINDOW w AS(PARTITION BY part ORDER BY seg_i)
 ), numbered AS MATERIALIZED (
  SELECT s.*,sum(begins) OVER(PARTITION BY part ORDER BY seg_i ROWS UNBOUNDED PRECEDING)-1 AS sequence
  FROM split AS s
 ), vertices AS (
  SELECT part,sequence,total_m,2*positive_i AS ord,first_p AS point,base_m+lo*len AS measure FROM numbered WHERE begins=1
  UNION ALL
  SELECT part,sequence,total_m,2*positive_i+1,last_p,base_m+hi*len FROM numbered
 ), fragments AS (
  SELECT part,sequence,total_m,ST_MakeLine(point ORDER BY ord) AS path,array_agg(measure ORDER BY ord) AS measures
  FROM vertices GROUP BY part,sequence,total_m
  UNION ALL
  SELECT p.part,0::bigint,p.total_m,ST_Force2D(p.measured),
         (SELECT array_agg(ST_M(d.geom) ORDER BY d.path) FROM ST_DumpPoints(p.measured) AS d)
  FROM parts AS p WHERE p.inside
 ), snapped AS MATERIALIZED (
  SELECT f.*,ST_AsMVTGeom(path,b.tile,4096,1024,false) AS encoded,
         (SELECT string_agg(int2send(round((ST_X(d.geom)-ST_XMin(b.tile))/b.grid)::smallint)
                   ||int2send(round((ST_YMax(b.tile)-ST_Y(d.geom))/b.grid)::smallint),''::bytea ORDER BY d.path)
          FROM ST_DumpPoints(f.path) AS d) AS expected_xy
  FROM fragments AS f
 )
 SELECT s.*,p.actual_xy,p.payload
 FROM snapped AS s CROSS JOIN LATERAL (
  SELECT string_agg(int2send(ST_X(d.geom)::smallint)||int2send(ST_Y(d.geom)::smallint),''::bytea ORDER BY d.path) AS actual_xy,
         string_agg(float8send(s.measures[d.path[1]])||int2send(ST_X(d.geom)::smallint)||int2send(ST_Y(d.geom)::smallint),''::bytea ORDER BY d.path) AS payload
  FROM ST_DumpPoints(s.encoded) AS d
 ) AS p
) AS v
ORDER BY r.source_key,v.part,v.sequence
) AS q WHERE ST_TileEnvelope(17,40008,40004) IS NOT NULL
) SELECT 'PBF|17/40008/40004|'||count(*)||'|'||count("__rms_line_measure")||'|'||encode(ST_AsMVT(q,'paths',4096,'geom'),'hex') FROM q;
