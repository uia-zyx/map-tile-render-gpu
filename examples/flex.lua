-- Full tagged objects: no filtering/mutation of original tags.
-- Untagged node/way geometry and relation memberships remain in slim tables.
local nodes = osm2pgsql.define_node_table('nodes', {
  {column='tags', type='jsonb', not_null=true},
  {column='geom', type='point', projection=3857},
}, {schema='region_raw'})
local ways = osm2pgsql.define_way_table('ways', {
  {column='tags', type='jsonb', not_null=true},
  {column='geom', type='linestring', projection=3857},
  {column='area_geom', type='polygon', projection=3857},
}, {schema='region_raw'})
local relations = osm2pgsql.define_relation_table('relations', {
  {column='tags', type='jsonb', not_null=true},
  {column='geom', type='geometry', projection=3857},
  {column='line_geom', type='multilinestring', projection=3857},
  {column='area_geom', type='multipolygon', projection=3857},
}, {schema='region_raw'})

local function area(tags)
  if tags.area=='no' then return false end
  if tags.area=='yes' then return true end
  if tags.highway or tags.barrier or tags.railway or tags.waterway and tags.waterway~='riverbank' then return false end
  if tags.natural=='coastline' or tags.natural=='cliff' or tags.natural=='ridge' or tags.natural=='tree_row' then return false end
  for _, key in ipairs({'building','building:part','landuse','natural','leisure','amenity','tourism','historic','aeroway','man_made','sport','place','boundary','water','wetland','shop','office','healthcare'}) do
    if tags[key] and tags[key]~='no' then return true end
  end
  return tags.waterway=='riverbank'
end

function osm2pgsql.process_node(o)
  nodes:insert({tags=o.tags,geom=o:as_point()})
end

function osm2pgsql.process_way(o)
  local row={tags=o.tags,geom=o:as_linestring()}
  if o.is_closed and area(o.tags) then row.area_geom=o:as_polygon() end
  ways:insert(row)
end

function osm2pgsql.process_relation(o)
  local row={tags=o.tags,geom=o:as_geometrycollection()}
  if o.tags.type=='multipolygon' or o.tags.type=='boundary' then
    row.area_geom=o:as_multipolygon()
  end
  if o.tags.type=='route' or o.tags.type=='boundary' or o.tags.boundary then
    row.line_geom=o:as_multilinestring()
  end
  relations:insert(row)
end
