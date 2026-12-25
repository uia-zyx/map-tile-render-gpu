-- Raw data stays restricted. Renderer sees presentation-only indexed tables.
CREATE FUNCTION region_meta.theme(t jsonb) RETURNS jsonb
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
 SELECT coalesce(jsonb_object_agg(key,left(value,256)), '{}') FROM jsonb_each_text(t)
 WHERE key=ANY(ARRAY['name','name:ru','name:en','name:fr','ref','highway','railway','waterway','barrier','natural','landuse','leisure','amenity','tourism','historic','man_made','building','building:levels','building:part','building:material','building:fireproof','fireproof','height','ele','population','aeroway','public_transport','shop','office','healthcare','emergency','sport','military','boundary','place','power','water','wetland','surface','smoothness','tracktype','lanes','maxspeed','bridge','tunnel','layer','lit','oneway','access','wheelchair','route','crossing','shelter','entrance','religion','denomination','roof:shape','roof:levels','embankment','cutting','intermittent','width','tidal','construction','service','network','cycleway','footway','aerialway','traffic_calming','historic:period','admin_level','junction','motorroad','maxweight','maxheight','maxwidth','vehicle','motor_vehicle','bicycle','foot','sidewalk','cycleway:left','cycleway:right','lanes:forward','lanes:backward','turn:lanes','seasonal','ford','toll','access:conditional','service:vehicle','designation','incline','segregated','sidewalk:left','sidewalk:right']) AND value<>''
$$;

CREATE FUNCTION region_meta.classify(layer text,t jsonb) RETURNS text[]
LANGUAGE plpgsql IMMUTABLE STRICT PARALLEL SAFE AS $$
DECLARE k text; v text; n text:=t->>'natural'; l text:=t->>'landuse'; e text:=t->>'leisure';
BEGIN
 IF layer='points' THEN
   IF t->>'highway' IN ('bus_stop','elevator','platform','traffic_signals') THEN RETURN ARRAY['transport',t->>'highway']; END IF;
   FOREACH k IN ARRAY ARRAY['place','amenity','tourism','historic','railway','natural','man_made','building','leisure','landuse','highway','barrier','public_transport','shop','office','healthcare','emergency','aeroway','power','entrance','sport'] LOOP
     v:=nullif(t->>k,''); IF v IS NOT NULL THEN RETURN ARRAY[k,v]; END IF;
   END LOOP;
 ELSIF layer='lines' THEN
   IF n='coastline' THEN RETURN ARRAY['coastline','coastline']; END IF;
   FOREACH k IN ARRAY ARRAY['highway','railway','waterway','barrier','aerialway','aeroway','power','man_made','natural','boundary','public_transport','leisure','route'] LOOP
     v:=nullif(t->>k,''); IF v IS NOT NULL THEN RETURN ARRAY[CASE k WHEN 'highway' THEN 'road' WHEN 'railway' THEN 'rail' ELSE k END,v]; END IF;
   END LOOP;
 ELSE
   IF nullif(t->>'building','') IS NOT NULL AND t->>'building'<>'no' THEN RETURN ARRAY['building',t->>'building']; END IF;
   IF nullif(t->>'building:part','') IS NOT NULL AND t->>'building:part'<>'no' THEN RETURN ARRAY['building_part',t->>'building:part']; END IF;
   IF n IN ('water','bay','wetland') OR l IN ('reservoir','basin') OR t->>'waterway'='riverbank' OR e='swimming_pool' OR t->>'amenity'='fountain' THEN
      RETURN ARRAY['water',coalesce(n,l,t->>'waterway',e,t->>'amenity')]; END IF;
   IF n IN ('wood','grassland','scrub','heath','shrubbery') OR l IN ('forest','grass','meadow','recreation_ground','orchard') OR e IN ('park','garden','nature_reserve','golf_course') THEN
      RETURN ARRAY['green',coalesce(n,l,e)]; END IF;
   FOREACH k IN ARRAY ARRAY['landuse','natural','amenity','leisure','tourism','historic','aeroway','man_made','railway','sport','boundary','place','power','public_transport','shop','office'] LOOP
      v:=nullif(t->>k,''); IF v IS NOT NULL THEN RETURN ARRAY[k,v]; END IF;
   END LOOP;
 END IF;
 RETURN ARRAY['other',''];
END $$;

CREATE FUNCTION region_meta.settlement(v text) RETURNS text
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
 SELECT CASE lower(trim(v)) WHEN 'town' THEN 'urban_type' WHEN 'urban_type_settlement' THEN 'urban_type'
 WHEN 'urban-type_settlement' THEN 'urban_type' WHEN 'urban-type settlement' THEN 'urban_type'
 WHEN 'village' THEN 'rural' WHEN 'hamlet' THEN 'rural' END
$$;

CREATE FUNCTION region_meta.quarter(t jsonb, inherited text) RETURNS jsonb
LANGUAGE plpgsql IMMUTABLE PARALLEL SAFE AS $$
DECLARE m text:=lower(trim(coalesce(t->>'building:material',''))); a text:=lower(trim(coalesce(t->>'building:fireproof','')));
 b text:=lower(trim(coalesce(t->>'fireproof',''))); p text:=lower(trim(coalesce(t->>'place',''))); cls text; basis text;
BEGIN
 IF (a<>'' OR b<>'') AND a IN ('','yes','true','1') AND b IN ('','yes','true','1') AND NOT EXISTS
  (SELECT 1 FROM unnest(string_to_array(m,';')) AS material(v) WHERE trim(v) IN ('wood','timber','plywood','osb','chipboard','wooden','log','straw','straw_bale','thatch','reed','bamboo','plastic'))
 THEN cls:='noncombustible'; basis:='explicit_fireproof_tag';
 ELSIF a='' AND b='' AND m IN ('brick','stone','concrete','reinforced_concrete','masonry','concrete_block')
 THEN cls:='noncombustible'; basis:='material_proxy:'||m;
 ELSIF region_meta.settlement(p) IS NOT NULL THEN cls:=region_meta.settlement(p); basis:='direct_place:'||p;
 ELSIF p='' AND inherited IN ('urban_type','rural') THEN cls:=inherited; basis:='contained_place_polygon';
 ELSE cls:='unknown'; basis:='unclassified'; END IF;
 RETURN jsonb_build_object('map:quarter_class',cls,'map:quarter_basis',basis);
END $$;

CREATE FUNCTION region_meta.priority(kind text,category text,name text) RETURNS integer
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
 SELECT CASE
 WHEN kind='place' AND category IN ('city','town') THEN 100
 WHEN kind='amenity' AND category IN ('hospital','clinic') THEN 98
 WHEN kind='railway' AND category IN ('station','halt') THEN 96
 WHEN kind IN ('natural','man_made') AND category IN ('peak','spring','water_well','water_tower','lighthouse') THEN 92
 WHEN kind='place' THEN 75 WHEN kind='road' THEN CASE category WHEN 'motorway' THEN 94 WHEN 'trunk' THEN 90 WHEN 'primary' THEN 85 WHEN 'secondary' THEN 75 WHEN 'tertiary' THEN 65 WHEN 'residential' THEN 44 ELSE 28 END
 WHEN category IN ('bench','waste_basket','bollard','kerb','tree','street_lamp','crossing','give_way') THEN 6
 WHEN name<>'' THEN 40 ELSE 15 END
$$;

CREATE TABLE map_region.points AS
SELECT 'n'||node_id AS id, coalesce(tags->>'name:ru',tags->>'name',tags->>'name:en','') AS name,
  class[1] AS kind,class[2] AS category,geom::geometry(Point,3857) AS geom,region_meta.theme(tags) AS tags,
  region_meta.priority(class[1],class[2],coalesce(tags->>'name:ru',tags->>'name','')) AS label_priority
FROM region_raw.nodes CROSS JOIN LATERAL (SELECT region_meta.classify('points',tags) AS class) x
WHERE geom IS NOT NULL AND NOT ST_IsEmpty(geom);

CREATE TABLE map_region.lines AS
WITH raw AS (
 SELECT 'w'||way_id AS id,tags,ST_Multi(geom) AS geom FROM region_raw.ways WHERE area_geom IS NULL OR tags?'boundary'
 UNION ALL SELECT 'r'||relation_id,tags,line_geom FROM region_raw.relations WHERE line_geom IS NOT NULL
)
SELECT id,coalesce(tags->>'name:ru',tags->>'name',tags->>'name:en',tags->>'ref','') AS name,
  class[1] AS kind,class[2] AS category,geom::geometry(MultiLineString,3857) AS geom,region_meta.theme(tags) AS tags,
  region_meta.priority(class[1],class[2],coalesce(tags->>'name:ru',tags->>'name','')) AS label_priority
FROM raw CROSS JOIN LATERAL (SELECT region_meta.classify('lines',tags) AS class) x
WHERE geom IS NOT NULL AND NOT ST_IsEmpty(geom);

CREATE TABLE map_region.areas AS
WITH raw AS (
 SELECT 'w'||way_id AS id,tags,ST_Multi(area_geom) AS geom FROM region_raw.ways WHERE area_geom IS NOT NULL
 UNION ALL SELECT 'r'||relation_id,tags,area_geom FROM region_raw.relations WHERE area_geom IS NOT NULL
)
SELECT id,coalesce(tags->>'name:ru',tags->>'name',tags->>'name:en','') AS name,
  class[1] AS kind,class[2] AS category,
  ST_Multi(ST_CollectionExtract(CASE WHEN ST_IsValid(geom) THEN geom ELSE ST_MakeValid(geom) END,3))::geometry(MultiPolygon,3857) AS geom,
  region_meta.theme(tags) AS tags,region_meta.priority(class[1],class[2],coalesce(tags->>'name:ru',tags->>'name','')) AS label_priority
FROM raw CROSS JOIN LATERAL (SELECT region_meta.classify('areas',tags) AS class) x
WHERE geom IS NOT NULL AND NOT ST_IsEmpty(geom);
DELETE FROM map_region.areas WHERE ST_IsEmpty(geom);

-- Only actual complete, valid settlement polygons; not nearby settlement nodes.
CREATE TEMP TABLE settlement_context ON COMMIT DROP AS
SELECT geom,region_meta.settlement(tags->>'place') AS cls FROM map_region.areas
WHERE kind IN ('place','boundary','landuse') AND region_meta.settlement(tags->>'place') IS NOT NULL AND ST_IsValid(geom);
CREATE INDEX ON settlement_context USING gist(geom);
ANALYZE settlement_context;
-- Direct evidence first; containment consulted only for absent direct place and unknown.
UPDATE map_region.areas SET tags=tags||region_meta.quarter(tags,NULL)
WHERE kind='building' OR (kind='landuse' AND category IN ('residential','commercial','retail','industrial','institutional','civic','education','religious'));
UPDATE map_region.areas a SET tags=a.tags||region_meta.quarter(a.tags,(
 SELECT CASE WHEN count(DISTINCT s.cls)=1 THEN min(s.cls) ELSE NULL END FROM settlement_context s
 WHERE s.geom && a.geom AND ST_Contains(s.geom,a.geom)
))
WHERE a.tags->>'map:quarter_class'='unknown' AND coalesce(trim(a.tags->>'place'),'')=''
  AND EXISTS (SELECT 1 FROM settlement_context s WHERE s.geom && a.geom AND ST_Contains(s.geom,a.geom));

ALTER TABLE map_region.points ADD PRIMARY KEY(id);
ALTER TABLE map_region.lines ADD PRIMARY KEY(id);
ALTER TABLE map_region.areas ADD PRIMARY KEY(id);
CREATE INDEX ON map_region.points USING gist(geom);
CREATE INDEX ON map_region.lines USING gist(geom);
CREATE INDEX ON map_region.areas USING gist(geom);
CREATE INDEX ON map_region.points(kind,category);
CREATE INDEX ON map_region.lines(kind,category);
CREATE INDEX ON map_region.areas(kind,category);
ANALYZE map_region.points;
ANALYZE map_region.lines;
ANALYZE map_region.areas;

-- A quarter may acquire a cartographic material class only from strong
-- evidence in fully contained actual building footprints. No city-name,
-- population, proximity or single-building inference. Unknown footprints
-- count in the denominator; union prevents overlapping footprints inflating area.
CREATE FUNCTION region_meta.quarter_material_majority(total_area double precision,proven_area double precision,proven_count bigint)
RETURNS boolean LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $majority$
 SELECT proven_count>=2 AND total_area>0 AND proven_area>=total_area*0.60
$majority$;
WITH eligible AS MATERIALIZED (
 SELECT id,geom FROM map_region.areas
 WHERE kind='landuse' AND category IN ('residential','commercial','retail','industrial','institutional','civic','education','religious')
   AND tags->>'map:quarter_class'='unknown'
   AND NOT (tags ?| ARRAY['building:material','building:fireproof','fireproof'])
), measured AS (
 SELECT q.id,
   count(DISTINCT ST_AsEWKB(b.geom)) FILTER (WHERE b.tags->>'map:quarter_class'='noncombustible') AS proven_count,
   count(DISTINCT ST_AsEWKB(b.geom)) AS total_count,
   ST_Area(ST_UnaryUnion(ST_Collect(b.geom))) AS total_area,
   ST_Area(ST_UnaryUnion(ST_Collect(b.geom) FILTER (WHERE b.tags->>'map:quarter_class'='noncombustible'))) AS proven_area
 FROM eligible q JOIN map_region.areas b ON b.kind='building' AND b.geom && q.geom AND ST_Covers(q.geom,b.geom)
 GROUP BY q.id
 HAVING count(DISTINCT ST_AsEWKB(b.geom)) FILTER (WHERE b.tags->>'map:quarter_class'='noncombustible')>=2
)
UPDATE map_region.areas q SET tags=q.tags||jsonb_build_object(
 'map:quarter_class','noncombustible',
 'map:quarter_basis','contained_buildings_material_majority',
 'map:quarter_source_class','unknown',
 'map:quarter_material_proven_count',m.proven_count::text,
 'map:quarter_material_total_count',m.total_count::text,
 'map:quarter_material_area_fraction',round(least(m.proven_area/m.total_area,1)::numeric,6)::text
)
FROM measured m WHERE q.id=m.id AND region_meta.quarter_material_majority(m.total_area,m.proven_area,m.proven_count);

ANALYZE map_region.areas;

-- Cartographic overview z0–9: 1200px shared-label halo can cover a whole
-- region. Query a separate physically indexed, simplified data set instead
-- of reading every building/POI/small polygon and discarding it after SQL.
-- Raw and detailed tables above are unchanged; no geometry class inference.
CREATE TABLE map_region.overview_areas AS
SELECT id,name,kind,category,
 ST_Multi(ST_CollectionExtract(ST_SimplifyPreserveTopology(geom,60),3))::geometry(MultiPolygon,3857) AS geom,tags,label_priority
FROM map_region.areas
WHERE (kind='landuse' AND category='farmland' AND ST_Area(geom)>=150000)
   OR (kind IN ('green','natural') AND ST_Area(geom)>=80000)
   OR (kind='water' AND ST_Area(geom)>=25000)
   OR (kind NOT IN ('landuse','green','natural','water','building','boundary') AND tags->>'admin_level' IN ('2','3','4','5','6'));
CREATE TABLE map_region.overview_lines AS
SELECT id,name,kind,category,
 ST_Multi(ST_CollectionExtract(ST_SimplifyPreserveTopology(geom,60),2))::geometry(MultiLineString,3857) AS geom,tags,label_priority
FROM map_region.lines
WHERE (kind='road' AND category IN ('motorway','trunk','primary','secondary'))
   OR (kind='rail' AND category='rail')
   OR (kind='waterway' AND category='river')
   OR kind='coastline'
   OR (kind='boundary' AND tags->>'admin_level' IN ('2','3','4','5','6'));
CREATE TABLE map_region.overview_points AS
SELECT * FROM map_region.points
WHERE kind='place' AND category IN ('country','state','region','province','city','town') AND name<>'';
DO $$
DECLARE t text;
BEGIN
 FOREACH t IN ARRAY ARRAY['overview_areas','overview_lines','overview_points'] LOOP
  EXECUTE format('DELETE FROM map_region.%I WHERE ST_IsEmpty(geom)',t);
  EXECUTE format('ALTER TABLE map_region.%I ADD PRIMARY KEY(id)',t);
  EXECUTE format('CREATE INDEX ON map_region.%I USING gist(geom)',t);
  EXECUTE format('CREATE INDEX ON map_region.%I(kind,category)',t);
  EXECUTE format('ANALYZE map_region.%I',t);
 END LOOP;
END $$;

-- Midscale z12–14: group actual building footprints in deterministic
-- EPSG:3857 500m cells by their existing class. A union only dissolves
-- touching/overlapping same-class geometry; no inter-building gap is filled
-- and no different classes are merged. Individual raw footprints are unchanged.
CREATE TABLE map_region.mid_buildings AS
WITH assigned AS (
 SELECT id,geom,
  floor(ST_X(ST_PointOnSurface(geom))/500)::bigint AS gx,
  floor(ST_Y(ST_PointOnSurface(geom))/500)::bigint AS gy,
  coalesce(tags->>'map:quarter_class','unknown') AS cls
 FROM map_region.areas WHERE kind='building'
), grouped AS (
 SELECT gx,gy,cls,count(*)::integer AS member_count,
  ST_UnaryUnion(ST_Collect(geom ORDER BY id)) AS geom
 FROM assigned GROUP BY gx,gy,cls
)
SELECT 'grid:'||gx||':'||gy||':'||cls AS id,''::text AS name,
 'building'::text AS kind,'grouped_footprints'::text AS category,
 ST_Multi(ST_CollectionExtract(geom,3))::geometry(MultiPolygon,3857) AS geom,
 jsonb_build_object('map:quarter_class',cls,'map:quarter_basis','same_class_group') AS tags,
 15::integer AS label_priority,member_count
FROM grouped;
ALTER TABLE map_region.mid_buildings ADD PRIMARY KEY(id);
CREATE INDEX ON map_region.mid_buildings USING gist(geom);
CREATE INDEX ON map_region.mid_buildings(kind,category);
ANALYZE map_region.mid_buildings;
