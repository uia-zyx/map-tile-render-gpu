-- Within an explicit transaction, after the empty database check.
CREATE SCHEMA osm_demo;
REVOKE ALL ON SCHEMA osm_demo FROM PUBLIC;
CREATE TEMP TABLE stage_points (id text,name text,kind text,category text,geometry_json text) ON COMMIT DROP;
CREATE TEMP TABLE stage_lines (LIKE stage_points) ON COMMIT DROP;
CREATE TEMP TABLE stage_areas (LIKE stage_points) ON COMMIT DROP;
\copy stage_points FROM 'points.csv' WITH (FORMAT csv)
\copy stage_lines FROM 'lines.csv' WITH (FORMAT csv)
\copy stage_areas FROM 'areas.csv' WITH (FORMAT csv)
CREATE TABLE osm_demo.points (
  id text PRIMARY KEY, name text NOT NULL, kind text NOT NULL, category text NOT NULL,
  geom geometry(Point,3857) NOT NULL,
  -- Derived thematic cartographic rank; not a new factual OSM attribute.
  -- Existing volumes from earlier versions remain usable with fallback ties.
  label_priority integer GENERATED ALWAYS AS (
    CASE
      WHEN kind='place' AND category IN ('city','town') THEN 100
      WHEN kind='amenity' AND category IN ('hospital','clinic') THEN 98
      WHEN kind='railway' AND category IN ('station','halt') THEN 96
      WHEN kind IN ('natural','man_made') AND category IN ('peak','spring','water_well','water_tower','lighthouse') THEN 92
      WHEN kind='amenity' AND category IN ('university','place_of_worship') THEN 90
      WHEN kind='historic' AND category IN ('castle','monument','memorial') THEN 80
      WHEN kind='place' THEN 75
      WHEN kind='amenity' AND category IN ('school','library','townhall','theatre') THEN 70
      WHEN kind='tourism' AND category IN ('museum','viewpoint','attraction') THEN 65
      WHEN category='bench' THEN 5
      ELSE 20
    END
  ) STORED
);
INSERT INTO osm_demo.points (id,name,kind,category,geom)
SELECT id,coalesce(name,''),kind,coalesce(category,''),
       ST_Transform(ST_SetSRID(ST_GeomFromGeoJSON(geometry_json),4326),3857)
FROM stage_points;
CREATE TABLE osm_demo.lines (
  id text PRIMARY KEY, name text NOT NULL, kind text NOT NULL, category text NOT NULL,
  geom geometry(MultiLineString,3857) NOT NULL
);
INSERT INTO osm_demo.lines
SELECT id,coalesce(name,''),kind,coalesce(category,''),
       ST_Multi(ST_Transform(ST_SetSRID(ST_GeomFromGeoJSON(geometry_json),4326),3857))
FROM stage_lines;
CREATE TABLE osm_demo.areas (
  id text PRIMARY KEY, name text NOT NULL, kind text NOT NULL, category text NOT NULL,
  geom geometry(MultiPolygon,3857) NOT NULL
);
-- Repair invalid polygon topology without inventing features. Keep polygon component only.
WITH normalized AS (
  SELECT id,coalesce(name,'') AS name,kind,coalesce(category,'') AS category,
         ST_Multi(ST_CollectionExtract(ST_MakeValid(ST_Transform(ST_SetSRID(ST_GeomFromGeoJSON(geometry_json),4326),3857)),3)) AS geom
  FROM stage_areas
)
INSERT INTO osm_demo.areas
SELECT id,name,kind,category,geom FROM normalized WHERE NOT ST_IsEmpty(geom);
CREATE INDEX points_geom_gist ON osm_demo.points USING gist(geom);
CREATE INDEX lines_geom_gist ON osm_demo.lines USING gist(geom);
CREATE INDEX areas_geom_gist ON osm_demo.areas USING gist(geom);
CREATE INDEX points_kind_idx ON osm_demo.points(kind);
CREATE INDEX lines_kind_idx ON osm_demo.lines(kind);
CREATE INDEX areas_kind_idx ON osm_demo.areas(kind);
CREATE ROLE map_reader LOGIN PASSWORD :'reader_password';
ALTER ROLE map_reader SET default_transaction_read_only TO on;
GRANT USAGE ON SCHEMA osm_demo TO map_reader;
GRANT SELECT ON ALL TABLES IN SCHEMA osm_demo TO map_reader;
ANALYZE osm_demo.points;
ANALYZE osm_demo.lines;
ANALYZE osm_demo.areas;
\echo 'OSM example imported into a previously empty database'
