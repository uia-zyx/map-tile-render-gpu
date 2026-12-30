SET jit=off;
SET client_min_messages=error;
CREATE TEMP TABLE source_fixture(id text PRIMARY KEY, category text, rank integer, geom geometry(LineString,3857) NOT NULL);
WITH b AS(SELECT ST_TileEnvelope(14,5000,5000) g), p AS(
SELECT id,i,ST_SetSRID(ST_Point(ST_XMin(g)+(ST_XMax(g)-ST_XMin(g))*((id%40+.15+.7*i/199.)/40.),ST_YMin(g)+(ST_YMax(g)-ST_YMin(g))*((id/40+.5+.22*sin(id*17+i*.57))/50.)),3857) pt
FROM b, generate_series(0,1999) id,generate_series(0,199) i)
INSERT INTO source_fixture SELECT 'line-'||id,'road',id%9,ST_MakeLine(pt ORDER BY i) FROM p GROUP BY id;
WITH b AS(SELECT ST_TileEnvelope(14,5000,5000) g), p AS(
SELECT i,ST_SetSRID(ST_Point(ST_XMin(g)+(ST_XMax(g)-ST_XMin(g))*(-.1+1.2*i/22000.0),ST_YMin(g)+(ST_YMax(g)-ST_YMin(g))*(.4+.03*sin(i*.014))),3857) pt FROM b,generate_series(0,22000)i)
INSERT INTO source_fixture SELECT 'large-line','river',7,ST_MakeLine(pt ORDER BY i) FROM p;
SELECT 'ORACLE|'||count(*)||'|'||sum(octet_length(ST_AsBinary(ST_Transform(geom,4326),'NDR')))||'|'||max(octet_length(ST_AsBinary(ST_Transform(geom,4326),'NDR'))) FROM source_fixture;
SELECT 'ID|'||encode(decode(md5(id),'hex'),'hex')||'|'||encode(sha256(ST_AsBinary(ST_Transform(geom,4326),'NDR')),'hex')||'|'||octet_length(ST_AsBinary(ST_Transform(geom,4326),'NDR')) FROM source_fixture ORDER BY id;
-- One parent source selection, materialized WKB once; no feature split
-- across pages. Page ID derived from spatially sorted cumulative estimate.
WITH bounds AS MATERIALIZED(SELECT ST_TileEnvelope(14,5000,5000) tile, ST_Expand(ST_TileEnvelope(14,5000,5000),(ST_XMax(ST_TileEnvelope(14,5000,5000))-ST_XMin(ST_TileEnvelope(14,5000,5000)))/4.0) frame),
raw AS MATERIALIZED(SELECT t.id,category,rank,ST_Transform(t.geom,4326) native FROM source_fixture t CROSS JOIN bounds b WHERE t.geom && b.frame AND ST_Intersects(t.geom,b.frame)),
prepared AS MATERIALIZED(SELECT raw.*,ST_AsBinary(native,'NDR') wkb FROM raw),
weighted AS MATERIALIZED(SELECT prepared.*,octet_length(wkb) bytes,sha256(wkb) hash,(octet_length(wkb)+1399)/1400 chunks,
  2*octet_length(wkb)+256*((octet_length(wkb)+1399)/1400)+512 cost FROM prepared),
paged AS MATERIALIZED(SELECT weighted.*,COALESCE(sum(cost) OVER (ORDER BY ST_XMin(Box3D(native)),ST_YMin(Box3D(native)),id ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING),0)/262144 page FROM weighted),
packets AS(SELECT page,ST_AsMVTGeom(ST_Centroid(b.tile),b.tile,4096,1024,false) geom,
 'rmsw1:'||replace(encode(decode(md5(id),'hex')||int4send(i)||int4send(chunks)||int4send(bytes)||hash||substring(wkb FROM 1+i*1400 FOR 1400),'base64'),chr(10),'') AS "__rms_full_geometry",
 CASE WHEN i=0 THEN category END category,CASE WHEN i=0 THEN rank END rank FROM paged p CROSS JOIN bounds b CROSS JOIN LATERAL generate_series(0,p.chunks-1) i WHERE p.bytes BETWEEN 1 AND 1048576),
page_mvt AS(SELECT p.page,count(*) packets,ST_AsMVT(q,'l_aa',4096,'geom') pbf FROM packets p CROSS JOIN LATERAL (SELECT p.geom,p."__rms_full_geometry",p.category,p.rank) q GROUP BY p.page),
page_bounds AS(SELECT page,count(*) features,sum(bytes) wkb_bytes,ST_Extent(native) bbox FROM paged GROUP BY page)
SELECT 'PAGE|'||m.page||'|'||m.packets||'|'||p.features||'|'||p.wkb_bytes||'|'||p.bbox||'|'||encode(m.pbf,'hex') FROM page_mvt m JOIN page_bounds p USING(page) ORDER BY page;
WITH b AS (SELECT ST_TileEnvelope(22,1280131,1280126) tile), needed AS (SELECT ST_Expand(tile,(ST_XMax(tile)-ST_XMin(tile))*1200.0/256.0) frame FROM b)
SELECT 'CHILD|'||jsonb_build_object('type','FeatureCollection','features',coalesce(jsonb_agg(jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(t.geom,4326),15)::jsonb,'properties',jsonb_build_object('category',category,'rank',rank)) ORDER BY ST_XMin(Box3D(t.geom)),ST_YMin(Box3D(t.geom)),id),'[]'::jsonb))::text FROM source_fixture t CROSS JOIN needed b WHERE t.geom && b.frame;
