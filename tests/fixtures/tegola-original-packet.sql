SET jit=off;
CREATE TEMP TABLE packet_source(id text PRIMARY KEY, category text, rank integer, active boolean, nullable text, geom geometry(Geometry,3857) NOT NULL);
WITH bounds AS (SELECT ST_TileEnvelope(14,5000,5000) g), pts AS (
 SELECT i,ST_SetSRID(ST_Point(ST_XMin(g)+(ST_XMax(g)-ST_XMin(g))*(-1200+16*i)/4096.0,
 ST_YMax(g)-(ST_YMax(g)-ST_YMin(g))*(1400+6*(i%2))/4096.0),3857) p FROM bounds,generate_series(0,450)i)
INSERT INTO packet_source SELECT 'long-line','road',7,true,NULL,ST_MakeLine(p ORDER BY i) FROM pts;
WITH b AS (SELECT ST_TileEnvelope(14,5000,5000) g), geom AS (
 SELECT 'concave-hole' id,'area' category,9 rank,false active,'label' nullable,
 ST_GeomFromText('POLYGON((0 0,1600 0,1600 500,650 500,650 1400,0 1400,0 0),(150 200,150 400,400 400,400 200,150 200))',3857) p
 UNION ALL SELECT 'multi-line','river',3,true,NULL,ST_GeomFromText('MULTILINESTRING((-500 600,150 800,500 500,900 1000),(200 400,850 800,1500 200))',3857)
 UNION ALL SELECT 'multi-polygon','forest',2,false,'two areas',ST_GeomFromText('MULTIPOLYGON(((100 100,400 100,400 400,100 400,100 100)),((600 600,900 600,900 900,600 900,600 600)))',3857))
INSERT INTO packet_source SELECT id,category,rank,active,nullable,ST_Translate(p,ST_XMin(g)+150,ST_YMin(g)+200) FROM geom CROSS JOIN b;
SELECT 'ORACLE|'||id||'|'||encode(ST_AsBinary(ST_Transform(geom,4326),'NDR'),'hex')||'|'||jsonb_build_object('category',category,'rank',rank,'active',active,'nullable',nullable)::text FROM packet_source ORDER BY id;
WITH bounds AS MATERIALIZED(SELECT ST_TileEnvelope(14,5000,5000) tile, ST_Expand(ST_TileEnvelope(14,5000,5000),(ST_XMax(ST_TileEnvelope(14,5000,5000))-ST_XMin(ST_TileEnvelope(14,5000,5000)))/4.0) frame),
raw AS MATERIALIZED(SELECT t.id,category,rank,active,nullable,ST_AsBinary(ST_Transform(t.geom,4326),'NDR') AS wkb FROM packet_source t CROSS JOIN bounds b WHERE t.geom && b.frame AND ST_Intersects(t.geom,b.frame)),
prepared AS MATERIALIZED(SELECT raw.*,octet_length(wkb) bytes,sha256(wkb) hash, (octet_length(wkb)+1399)/1400 AS chunks FROM raw),
packets AS(
 SELECT ST_AsMVTGeom(ST_Centroid(b.tile),b.tile,4096,1024,false) geom,
 'rmsw1:'||replace(encode(decode(md5(id),'hex')||int4send(i)||int4send(chunks)||int4send(bytes)||hash||substring(wkb FROM 1+i*1400 FOR 1400),'base64'),chr(10),'') AS "__rms_full_geometry",
 CASE WHEN i=0 THEN category END category,CASE WHEN i=0 THEN rank END rank,CASE WHEN i=0 THEN active END active,CASE WHEN i=0 THEN nullable END nullable
 FROM prepared p CROSS JOIN bounds b CROSS JOIN LATERAL generate_series(0,p.chunks-1) i WHERE p.bytes<=65536
 UNION ALL
 SELECT ST_AsMVTGeom(ST_Centroid(b.tile),b.tile,4096,1024,false),NULL,NULL,NULL,NULL,NULL FROM prepared p CROSS JOIN bounds b WHERE p.bytes>65536
)
SELECT 'PACKET|'||count(*)||'|'||encode(ST_AsMVT(packets,'original_geometry',4096,'geom'),'hex') FROM packets;
-- Explicit fail-closed witness: cap too small, each oversized selected row
-- still emits a placeholder with missing metadata, never silently vanishes.
WITH b AS(SELECT ST_TileEnvelope(14,5000,5000) tile), p AS(
 SELECT ST_AsMVTGeom(ST_Centroid(tile),tile,4096,1024,false) geom,CASE WHEN octet_length(ST_AsBinary(ST_Transform(geom,4326),'NDR'))<=64 THEN 'valid' ELSE NULL END "__rms_full_geometry"
 FROM packet_source CROSS JOIN b)
SELECT 'OVERFLOW|'||count(*)||'|'||count("__rms_full_geometry")||'|'||encode(ST_AsMVT(p,'original_geometry',4096,'geom'),'hex') FROM p;

SELECT 'JSON9|'||jsonb_build_object('type','FeatureCollection','features',jsonb_agg(jsonb_build_object('type','Feature','properties',jsonb_build_object('category',category,'rank',rank,'active',active,'nullable',nullable),'geometry',ST_AsGeoJSON(ST_Transform(geom,4326),9,0)::jsonb) ORDER BY ST_XMin(Box3D(geom)),ST_YMin(Box3D(geom)),id))::text FROM packet_source;
SELECT 'JSON15|'||jsonb_build_object('type','FeatureCollection','features',jsonb_agg(jsonb_build_object('type','Feature','properties',jsonb_build_object('category',category,'rank',rank,'active',active,'nullable',nullable),'geometry',ST_AsGeoJSON(ST_Transform(geom,4326),15,0)::jsonb) ORDER BY ST_XMin(Box3D(geom)),ST_YMin(Box3D(geom)),id))::text FROM packet_source;
