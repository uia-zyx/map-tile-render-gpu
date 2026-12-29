CREATE EXTENSION IF NOT EXISTS postgis;
CREATE EXTENSION IF NOT EXISTS pg_stat_statements;
CREATE SCHEMA sdk_fixture;
CREATE TABLE sdk_fixture.features (
  id integer PRIMARY KEY,
  kind text NOT NULL,
  geom geometry(Geometry,3857) NOT NULL
);
INSERT INTO sdk_fixture.features VALUES
  (1,'visible',ST_Transform(ST_GeomFromText('POLYGON((37.59 54.17,37.65 54.17,37.65 54.21,37.59 54.21,37.59 54.17))',4326),3857)),
  (2,'visible',ST_Transform(ST_GeomFromText('LINESTRING(37.58 54.20,37.62 54.19,37.66 54.18)',4326),3857)),
  (3,'visible',ST_Transform(ST_GeomFromText('POINT(37.62 54.19)',4326),3857)),
  (4,'hidden',ST_Transform(ST_GeomFromText('POINT(37.62 54.19)',4326),3857));
CREATE INDEX sdk_features_gist ON sdk_fixture.features USING gist(geom);
ANALYZE sdk_fixture.features;
CREATE ROLE sdk_reader LOGIN PASSWORD :'reader_password';
ALTER ROLE sdk_reader SET default_transaction_read_only TO on;
GRANT USAGE ON SCHEMA sdk_fixture TO sdk_reader;
GRANT SELECT ON sdk_fixture.features TO sdk_reader;
SELECT pg_stat_statements_reset();
