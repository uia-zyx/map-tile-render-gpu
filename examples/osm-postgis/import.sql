-- Within an explicit transaction, after the empty database check.
CREATE SCHEMA osm_demo;
REVOKE ALL ON SCHEMA osm_demo FROM PUBLIC;
CREATE TEMP TABLE stage_points (id text,name text,kind text,category text,geometry_json text,tags jsonb,label_priority integer) ON COMMIT DROP;
CREATE TEMP TABLE stage_lines (LIKE stage_points) ON COMMIT DROP;
CREATE TEMP TABLE stage_areas (LIKE stage_points) ON COMMIT DROP;
\copy stage_points FROM 'points.csv' WITH (FORMAT csv)
\copy stage_lines FROM 'lines.csv' WITH (FORMAT csv)
\copy stage_areas FROM 'areas.csv' WITH (FORMAT csv)
CREATE TABLE osm_demo.points (
  id text PRIMARY KEY, name text NOT NULL, kind text NOT NULL, category text NOT NULL,
  geom geometry(Point,3857) NOT NULL,
  tags jsonb NOT NULL, label_priority integer NOT NULL
);
INSERT INTO osm_demo.points (id,name,kind,category,geom,tags,label_priority)
SELECT id,coalesce(name,''),kind,coalesce(category,''),
       ST_Transform(ST_SetSRID(ST_GeomFromGeoJSON(geometry_json),4326),3857),tags,label_priority
FROM stage_points;
CREATE TABLE osm_demo.lines (
  id text PRIMARY KEY, name text NOT NULL, kind text NOT NULL, category text NOT NULL,
  geom geometry(MultiLineString,3857) NOT NULL,
  tags jsonb NOT NULL, label_priority integer NOT NULL
);
INSERT INTO osm_demo.lines
SELECT id,coalesce(name,''),kind,coalesce(category,''),
       ST_Multi(ST_Transform(ST_SetSRID(ST_GeomFromGeoJSON(geometry_json),4326),3857)),tags,label_priority
FROM stage_lines;
CREATE TABLE osm_demo.areas (
  id text PRIMARY KEY, name text NOT NULL, kind text NOT NULL, category text NOT NULL,
  geom geometry(MultiPolygon,3857) NOT NULL,
  tags jsonb NOT NULL, label_priority integer NOT NULL
);
-- Repair invalid polygon topology without inventing features. Keep polygon component only.
WITH normalized AS (
  SELECT id,coalesce(name,'') AS name,kind,coalesce(category,'') AS category,
         ST_Multi(ST_CollectionExtract(ST_MakeValid(ST_Transform(ST_SetSRID(ST_GeomFromGeoJSON(geometry_json),4326),3857)),3)) AS geom,
         tags,label_priority
  FROM stage_areas
)
INSERT INTO osm_demo.areas
SELECT id,name,kind,category,geom,tags,label_priority FROM normalized WHERE NOT ST_IsEmpty(geom);
CREATE INDEX points_geom_gist ON osm_demo.points USING gist(geom);
CREATE INDEX lines_geom_gist ON osm_demo.lines USING gist(geom);
CREATE INDEX areas_geom_gist ON osm_demo.areas USING gist(geom);
CREATE INDEX points_kind_idx ON osm_demo.points(kind,category);
CREATE INDEX lines_kind_idx ON osm_demo.lines(kind,category);
CREATE INDEX areas_kind_idx ON osm_demo.areas(kind,category);
CREATE ROLE map_reader LOGIN PASSWORD :'reader_password';
ALTER ROLE map_reader SET default_transaction_read_only TO on;
GRANT USAGE ON SCHEMA osm_demo TO map_reader;
GRANT SELECT ON ALL TABLES IN SCHEMA osm_demo TO map_reader;
ANALYZE osm_demo.points;
ANALYZE osm_demo.lines;
ANALYZE osm_demo.areas;
\echo 'OSM example imported into a previously empty database'
