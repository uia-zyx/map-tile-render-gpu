-- Deterministic synthetic dense PostGIS parent, no external/user data.
CREATE EXTENSION IF NOT EXISTS postgis;
CREATE EXTENSION IF NOT EXISTS pg_stat_statements;
CREATE SCHEMA map_tile_test;
CREATE TABLE map_tile_test.paged_dense (
  id integer NOT NULL, kind text NOT NULL, name text NOT NULL,
  rank integer, active boolean, tags jsonb, detail text,
  geom geometry(Polygon,3857) NOT NULL
);
INSERT INTO map_tile_test.paged_dense
SELECT i, CASE WHEN i<=60000 THEN 'building' ELSE 'overflow' END,
       'fixture-'||(i%89), i%7, i%3=0,
       jsonb_build_object('building','yes','nested',jsonb_build_object('rank',i%7)),
       repeat('x',220),
       ST_Transform(ST_MakeEnvelope(
         36.0 + ((i-1)%300)*0.00004,
         51.0 + (((i-1)/300)%200)*0.00004,
         36.0 + ((i-1)%300)*0.00004 + 0.00002,
         51.0 + (((i-1)/300)%200)*0.00004 + 0.00002,4326),3857)
FROM generate_series(1,120000) i;
-- Real duplicate source row; a correct page stream must not deduplicate it.
INSERT INTO map_tile_test.paged_dense SELECT * FROM map_tile_test.paged_dense WHERE id=1;
CREATE INDEX paged_dense_way_idx ON map_tile_test.paged_dense USING gist(geom);
CREATE INDEX paged_dense_kind_idx ON map_tile_test.paged_dense(kind);
ANALYZE map_tile_test.paged_dense;
