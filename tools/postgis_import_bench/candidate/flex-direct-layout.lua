-- Static, one-pass presentation tables. Three geometry tables only; original
-- source PBF is retained in the managed generation. No cross-object SQL joins.
local function columns(geom)
  return {
    {column='id',type='text',not_null=true},
    {column='name',type='text',not_null=true},
    {column='kind',type='text',not_null=true},
    {column='category',type='text',not_null=true},
    {column='tags',type='jsonb',not_null=true},
    {column='label_priority',type='int',not_null=true},
    {column='overview',type='text',not_null=true},
    {column='way',type=geom,projection=3857,not_null=true},
  }
end
local function tabledef(name,geom,ids)
  return osm2pgsql.define_table({
    name=name,schema='direct_layout',ids=ids,columns=columns(geom),
    indexes={{column='way',method='gist'},{column={'kind','category'},method='btree'},
             {column='overview',method='btree'}}
  })
end
local family={}
local points={}
do local out=tabledef('planet_osm_point_places','point',{type='node',id_column='osm_id'})
  for _,kind in ipairs({'place'}) do points[kind]=out end end
do local out=tabledef('planet_osm_point_amenities','point',{type='node',id_column='osm_id'})
  for _,kind in ipairs({'amenity','tourism','historic','shop','office','healthcare','emergency'}) do points[kind]=out end end
do local out=tabledef('planet_osm_point_natural','point',{type='node',id_column='osm_id'})
  for _,kind in ipairs({'natural','man_made'}) do points[kind]=out end end
do local out=tabledef('planet_osm_point_transport','point',{type='node',id_column='osm_id'})
  for _,kind in ipairs({'transport','railway','highway','public_transport'}) do points[kind]=out end end
local points_other=tabledef('planet_osm_point_other','point',{type='node',id_column='osm_id'})
family[points]=points_other
local lines={}
do local out=tabledef('planet_osm_line_roads','multilinestring',{type='any',id_column='osm_id',type_column='osm_type'})
  for _,kind in ipairs({'road'}) do lines[kind]=out end end
do local out=tabledef('planet_osm_line_railways','multilinestring',{type='any',id_column='osm_id',type_column='osm_type'})
  for _,kind in ipairs({'rail'}) do lines[kind]=out end end
do local out=tabledef('planet_osm_line_waterways','multilinestring',{type='any',id_column='osm_id',type_column='osm_type'})
  for _,kind in ipairs({'waterway','coastline'}) do lines[kind]=out end end
do local out=tabledef('planet_osm_line_boundaries','multilinestring',{type='any',id_column='osm_id',type_column='osm_type'})
  for _,kind in ipairs({'boundary'}) do lines[kind]=out end end
do local out=tabledef('planet_osm_line_barriers','multilinestring',{type='any',id_column='osm_id',type_column='osm_type'})
  for _,kind in ipairs({'barrier'}) do lines[kind]=out end end
do local out=tabledef('planet_osm_line_infrastructure','multilinestring',{type='any',id_column='osm_id',type_column='osm_type'})
  for _,kind in ipairs({'aerialway','aeroway','power','man_made'}) do lines[kind]=out end end
local lines_other=tabledef('planet_osm_line_other','multilinestring',{type='any',id_column='osm_id',type_column='osm_type'})
family[lines]=lines_other
local areas={}
do local out=tabledef('planet_osm_polygon_buildings','multipolygon',{type='any',id_column='osm_id',type_column='osm_type'})
  for _,kind in ipairs({'building','building_part'}) do areas[kind]=out end end
do local out=tabledef('planet_osm_polygon_water','multipolygon',{type='any',id_column='osm_id',type_column='osm_type'})
  for _,kind in ipairs({'water'}) do areas[kind]=out end end
do local out=tabledef('planet_osm_polygon_landcover','multipolygon',{type='any',id_column='osm_id',type_column='osm_type'})
  for _,kind in ipairs({'green','natural','landuse'}) do areas[kind]=out end end
do local out=tabledef('planet_osm_polygon_boundaries','multipolygon',{type='any',id_column='osm_id',type_column='osm_type'})
  for _,kind in ipairs({'boundary'}) do areas[kind]=out end end
do local out=tabledef('planet_osm_polygon_amenities','multipolygon',{type='any',id_column='osm_id',type_column='osm_type'})
  for _,kind in ipairs({'amenity','tourism','leisure','historic','sport','shop','office'}) do areas[kind]=out end end
local areas_other=tabledef('planet_osm_polygon_other','multipolygon',{type='any',id_column='osm_id',type_column='osm_type'})
family[areas]=areas_other
local function contains(list,v)
  for _,x in ipairs(list) do if x==v then return true end end
  return false
end
local function nonempty(v) return v and v~='' end
local function first(t,keys)
  for _,k in ipairs(keys) do if nonempty(t[k]) then return t[k] end end
  return ''
end
local function area(t)
  if t.area=='no' then return false end
  if t.area=='yes' then return true end
  if t.highway or t.barrier or t.railway or t.waterway and t.waterway~='riverbank' then return false end
  if contains({'coastline','cliff','ridge','tree_row'},t.natural) then return false end
  for _,key in ipairs({'building','building:part','landuse','natural','leisure','amenity','tourism','historic','aeroway','man_made','sport','place','boundary','water','wetland','shop','office','healthcare'}) do
    if t[key] and t[key]~='no' then return true end
  end
  return t.waterway=='riverbank'
end
local function classify(layer,t)
  local keys
  if layer=='points' then
    if contains({'bus_stop','elevator','platform','traffic_signals'},t.highway) then return 'transport',t.highway end
    keys={'place','amenity','tourism','historic','railway','natural','man_made','building','leisure','landuse','highway','barrier','public_transport','shop','office','healthcare','emergency','aeroway','power','entrance','sport'}
  elseif layer=='lines' then
    if t.natural=='coastline' then return 'coastline','coastline' end
    keys={'highway','railway','waterway','barrier','aerialway','aeroway','power','man_made','natural','boundary','public_transport','leisure','route'}
  else
    if nonempty(t.building) and t.building~='no' then return 'building',t.building end
    if nonempty(t['building:part']) and t['building:part']~='no' then return 'building_part',t['building:part'] end
    if contains({'water','bay','wetland'},t.natural) or contains({'reservoir','basin'},t.landuse) or t.waterway=='riverbank' or t.leisure=='swimming_pool' or t.amenity=='fountain' then
      return 'water',first(t,{'natural','landuse','waterway','leisure','amenity'})
    end
    if contains({'wood','grassland','scrub','heath','shrubbery'},t.natural) or contains({'forest','grass','meadow','recreation_ground','orchard'},t.landuse) or contains({'park','garden','nature_reserve','golf_course'},t.leisure) then
      return 'green',first(t,{'natural','landuse','leisure'})
    end
    keys={'landuse','natural','amenity','leisure','tourism','historic','aeroway','man_made','railway','sport','boundary','place','power','public_transport','shop','office'}
  end
  for _,k in ipairs(keys) do
    if nonempty(t[k]) then
      return layer=='lines' and ({highway='road',railway='rail'})[k] or k,t[k]
    end
  end
  return 'other',''
end
local function priority(kind,cat,name)
  if kind=='place' and contains({'city','town'},cat) then return 100 end
  if kind=='amenity' and contains({'hospital','clinic'},cat) then return 98 end
  if kind=='railway' and contains({'station','halt'},cat) then return 96 end
  if contains({'natural','man_made'},kind) and contains({'peak','spring','water_well','water_tower','lighthouse'},cat) then return 92 end
  if kind=='place' then return 75 end
  if kind=='road' then return ({motorway=94,trunk=90,primary=85,secondary=75,tertiary=65,residential=44})[cat] or 28 end
  if contains({'bench','waste_basket','bollard','kerb','tree','street_lamp','crossing','give_way'},cat) then return 6 end
  return name~='' and 40 or 15
end
local function trimlower(v) return (v or ''):lower():match('^%s*(.-)%s*$') end
local function quarter(t)
  local m,a,b,p=trimlower(t['building:material']),trimlower(t['building:fireproof']),trimlower(t.fireproof),trimlower(t.place)
  local valid={'','yes','true','1'}
  local combustible=false
  for v in m:gmatch('[^;]+') do
    if contains({'wood','timber','plywood','osb','chipboard','wooden','log','straw','straw_bale','thatch','reed','bamboo','plastic'},trimlower(v)) then combustible=true end
  end
  if (a~='' or b~='') and contains(valid,a) and contains(valid,b) and not combustible then return 'noncombustible','explicit_fireproof_tag' end
  if a=='' and b=='' and contains({'brick','stone','concrete','reinforced_concrete','masonry','concrete_block'},m) then return 'noncombustible','material_proxy:'..m end
  if contains({'town','urban_type_settlement','urban-type_settlement','urban-type settlement'},p) then return 'urban_type','direct_place:'..p end
  if contains({'village','hamlet'},p) then return 'rural','direct_place:'..p end
  return 'unknown','unclassified'
end
local function overview(layer,t,k,c,g,name)
  local admin=contains({'2','3','4','5','6'},t.admin_level)
  if layer=='points' then return k=='place' and contains({'country','state','region','province','city','town'},c) and name~='' end
  if layer=='lines' then
    return (k=='road' and contains({'motorway','trunk','primary','secondary'},c)) or (k=='rail' and c=='rail') or (k=='waterway' and c=='river') or k=='coastline' or (k=='boundary' and admin)
  end
  -- Same projected area thresholds as the indexed derived overview, without
  -- copying or unioning geometry. Object area is computed once during import.
  local size=g:transform(3857):area()
  return (k=='landuse' and c=='farmland' and size>=150000) or
    (contains({'green','natural'},k) and size>=80000) or (k=='water' and size>=25000) or
    (not contains({'landuse','green','natural','water','building','boundary'},k) and admin)
end
local allowed={'name','name:ru','name:en','name:fr','ref','highway','railway','waterway','barrier','natural','landuse','leisure','amenity','tourism','historic','man_made','building','building:levels','building:part','building:material','building:fireproof','fireproof','height','ele','population','aeroway','public_transport','shop','office','healthcare','emergency','sport','military','boundary','place','power','water','wetland','surface','smoothness','tracktype','lanes','maxspeed','bridge','tunnel','layer','lit','oneway','access','wheelchair','route','crossing','shelter','entrance','religion','denomination','roof:shape','roof:levels','embankment','cutting','intermittent','width','tidal','construction','service','network','cycleway','footway','aerialway','traffic_calming','historic:period','admin_level','junction','motorroad','maxweight','maxheight','maxwidth','vehicle','motor_vehicle','bicycle','foot','sidewalk','cycleway:left','cycleway:right','lanes:forward','lanes:backward','turn:lanes','seasonal','ford','toll','access:conditional','service:vehicle','designation','incline','segregated','sidewalk:left','sidewalk:right'}
local function write(target,layer,o,g,prefix)
  if g:is_null() then return end
  local t=o.tags
  local k,c=classify(layer,t)
  local name=first(t,layer=='lines' and {'name:ru','name','name:en','ref'} or {'name:ru','name','name:en'})
  local tags={}
  for _,key in ipairs(allowed) do if nonempty(t[key]) then tags[key]=t[key] end end
  if k=='building' or (k=='landuse' and contains({'residential','commercial','retail','industrial','institutional','civic','education','religious'},c)) then
    tags['map:quarter_class'],tags['map:quarter_basis']=quarter(t)
  end
  target=target[k] or family[target]
  target:insert({id=prefix..o.id,name=name,kind=k,category=c,tags=tags,
    label_priority=priority(k,c,first(t,{'name:ru','name'})),
    overview=overview(layer,t,k,c,g,name) and 'yes' or 'no',way=g})
end
function osm2pgsql.process_node(o)
  write(points,'points',o,o:as_point(),'n')
end
function osm2pgsql.process_way(o)
  local polygon=o.is_closed and area(o.tags)
  if polygon then write(areas,'areas',o,o:as_polygon(),'w') end
  if not polygon or o.tags.boundary then write(lines,'lines',o,o:as_linestring(),'w') end
end
function osm2pgsql.process_relation(o)
  if o.tags.type=='multipolygon' or o.tags.type=='boundary' then write(areas,'areas',o,o:as_multipolygon(),'r') end
  if o.tags.type=='route' or o.tags.type=='boundary' or o.tags.boundary then write(lines,'lines',o,o:as_multilinestring(),'r') end
end
