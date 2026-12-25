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

-- A quarter may acquire a cartographic material class only from strong
-- evidence in fully contained actual building footprints. No city-name,
-- population, proximity or single-building inference. Unknown footprints
-- count in the denominator; union prevents overlapping footprints inflating area.
CREATE FUNCTION osm_demo.quarter_material_majority(total_area double precision,proven_area double precision,proven_count bigint)
RETURNS boolean LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $majority$
 SELECT proven_count>=2 AND total_area>0 AND proven_area>=total_area*0.60
$majority$;
WITH eligible AS MATERIALIZED (
 SELECT id,geom FROM osm_demo.areas
 WHERE kind='landuse' AND category IN ('residential','commercial','retail','industrial','institutional','civic','education','religious')
   AND tags->>'map:quarter_class'='unknown'
   AND NOT (tags ?| ARRAY['building:material','building:fireproof','fireproof'])
), measured AS (
 SELECT q.id,
   count(DISTINCT ST_AsEWKB(b.geom)) FILTER (WHERE b.tags->>'map:quarter_class'='noncombustible') AS proven_count,
   count(DISTINCT ST_AsEWKB(b.geom)) AS total_count,
   ST_Area(ST_UnaryUnion(ST_Collect(b.geom))) AS total_area,
   ST_Area(ST_UnaryUnion(ST_Collect(b.geom) FILTER (WHERE b.tags->>'map:quarter_class'='noncombustible'))) AS proven_area
 FROM eligible q JOIN osm_demo.areas b ON b.kind='building' AND b.geom && q.geom AND ST_Covers(q.geom,b.geom)
 GROUP BY q.id
 HAVING count(DISTINCT ST_AsEWKB(b.geom)) FILTER (WHERE b.tags->>'map:quarter_class'='noncombustible')>=2
)
UPDATE osm_demo.areas q SET tags=q.tags||jsonb_build_object(
 'map:quarter_class','noncombustible',
 'map:quarter_basis','contained_buildings_material_majority',
 'map:quarter_source_class','unknown',
 'map:quarter_material_proven_count',m.proven_count::text,
 'map:quarter_material_total_count',m.total_count::text,
 'map:quarter_material_area_fraction',round(least(m.proven_area/m.total_area,1)::numeric,6)::text
)
FROM measured m WHERE q.id=m.id AND osm_demo.quarter_material_majority(m.total_area,m.proven_area,m.proven_count);

ANALYZE osm_demo.areas;
\echo 'OSM example imported into a previously empty database'
