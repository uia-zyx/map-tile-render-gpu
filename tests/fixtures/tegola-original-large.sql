SET jit=off;
CREATE TEMP TABLE packet_source(id text PRIMARY KEY, category text, rank integer, active boolean, nullable text, geom geometry(Geometry,3857) NOT NULL);
WITH bounds AS (SELECT ST_TileEnvelope(14,5000,5000) g), pts AS (
SELECT i,ST_SetSRID(ST_Point(ST_XMin(g)+(ST_XMax(g)-ST_XMin(g))*(-.1+1.2*i/22000.0),ST_YMin(g)+(ST_YMax(g)-ST_YMin(g))*(.4+.03*sin(i*.014))),3857) p FROM bounds,generate_series(0,22000)i)
INSERT INTO packet_source SELECT 'large-line','road',7,true,NULL,ST_MakeLine(p ORDER BY i) FROM pts;
SELECT 'ORACLE|'||ST_NPoints(geom)||'|'||octet_length(ST_AsBinary(ST_Transform(geom,4326),'NDR'))||'|'||encode(sha256(ST_AsBinary(ST_Transform(geom,4326),'NDR')),'hex') FROM packet_source;
WITH bounds AS MATERIALIZED(SELECT ST_TileEnvelope(14,5000,5000) tile, ST_Expand(ST_TileEnvelope(14,5000,5000),(ST_XMax(ST_TileEnvelope(14,5000,5000))-ST_XMin(ST_TileEnvelope(14,5000,5000)))/4.0) frame),
raw AS MATERIALIZED(SELECT t.id,category,rank,active,nullable,ST_AsBinary(ST_Transform(t.geom,4326),'NDR') AS wkb FROM packet_source t CROSS JOIN bounds b WHERE t.geom && b.frame AND ST_Intersects(t.geom,b.frame)),
prepared AS MATERIALIZED(SELECT raw.*,octet_length(wkb) bytes,sha256(wkb) hash, (octet_length(wkb)+1399)/1400 AS chunks FROM raw),
packets AS(
 SELECT ST_AsMVTGeom(ST_Centroid(b.tile),b.tile,4096,1024,false) geom,
 'rmsw1:'||replace(encode(decode(md5(id),'hex')||int4send(i)||int4send(chunks)||int4send(bytes)||hash||substring(wkb FROM 1+i*1400 FOR 1400),'base64'),chr(10),'') AS "__rms_full_geometry",
 CASE WHEN i=0 THEN category END category,CASE WHEN i=0 THEN rank END rank,CASE WHEN i=0 THEN active END active,CASE WHEN i=0 THEN nullable END nullable
 FROM prepared p CROSS JOIN bounds b CROSS JOIN LATERAL generate_series(0,p.chunks-1) i WHERE p.bytes<=1048576
 UNION ALL
 SELECT ST_AsMVTGeom(ST_Centroid(b.tile),b.tile,4096,1024,false),NULL,NULL,NULL,NULL,NULL FROM prepared p CROSS JOIN bounds b WHERE p.bytes>1048576
)
SELECT 'PACKET|'||count(*)||'|'||encode(ST_AsMVT(packets,'original_geometry',4096,'geom'),'hex') FROM packets;
