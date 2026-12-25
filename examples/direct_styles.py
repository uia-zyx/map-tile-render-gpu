"""Map logical style layers to three physical presentation tables; no SQL text."""
from copy import deepcopy

TABLES = {
    "areas": "planet_osm_polygon",
    "lines": "planet_osm_line",
    "points": "planet_osm_point",
}


def direct_styles(draft):
    """Reuse the detailed style with indexed per-object overview selection.

    No grouping of footprints or spatial inheritance on this fast path.
    """
    draft = deepcopy(draft)
    catalog = draft["catalog"]
    source = catalog["sources"][0]
    tables = {}
    for table in source["tables"]:
        key = table["id"]
        if key in TABLES:
            tables[key] = {**table, "table": TABLES[key], "geometry_column": "way"}
    source["tables"] = list(tables.values())
    grouped = {key: [] for key in TABLES}
    overview_filter = {"op": "eq", "column": "overview", "value": "yes"}
    for tree in catalog["trees"]:
        key = tree["table_id"]
        if key == "mid_buildings":
            continue
        nodes = tree["nodes"]
        if key.startswith("overview_"):
            key = key.removeprefix("overview_")
            # Group filter applies to every descendant via the existing typed
            # catalog compiler; no custom query or unsafe SQL string.
            nodes = [{"kind": "group", "id": "direct-overview-" + key,
                      "title": "Обзорные объекты", "filter": overview_filter,
                      "children": nodes}]
        grouped[key].extend(nodes)
    catalog["trees"] = [{"source_id": source["id"], "table_id": key, "nodes": nodes}
                        for key, nodes in grouped.items()]
    draft["layers"] = [layer for layer in draft["layers"] if layer["id"] != "mid-buildings"]
    return draft


def classic_styles(draft, schema="public", view=None):
    """For the standard legacy osm2pgsql pgsql default.style tables (no DDL).

    These are intentionally independent of the Flex-only kind/category fields.
    The filters use only stable common scalar columns; tags/hstore is optional.
    """
    import re
    if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]{0,62}", schema) or schema.startswith("pg_") or schema=="information_schema":
        raise ValueError("Invalid user PostgreSQL schema")
    draft = deepcopy(draft)
    if view is not None:
        draft["view"] = view

    def cond(column, value, op="eq"):
        return {"op":op,"column":column,"value":value}
    def any_of(column, values):
        return {"op":"or","children":[cond(column,v) for v in values]}
    def both(*children):
        return {"op":"and","children":list(children)}
    def either(*children):
        return {"op":"or","children":list(children)}
    def present(column):
        return {"op":"is_not_null","column":column}
    def area_at_least(n):
        return cond("way_area",n,"gte")
    highway_major=["motorway","trunk","primary","motorway_link","trunk_link","primary_link"]
    highway_secondary=["secondary","tertiary","secondary_link","tertiary_link"]
    forest=either(cond("natural","wood"),cond("landuse","forest"))
    water=either(any_of("natural",["water","bay","wetland"]),any_of("landuse",["reservoir","basin"]),cond("waterway","riverbank"))
    green=either(any_of("landuse",["grass","meadow","orchard","recreation_ground"]),any_of("natural",["grassland","scrub","heath"]),any_of("leisure",["park","garden","nature_reserve","golf_course"]))
    admin=both(cond("boundary","administrative"),any_of("admin_level",["2","3","4","5","6"]))
    specs={
        "overview-landuse":("areas",both(cond("landuse","farmland"),area_at_least(150000)),"landuse"),
        "landuse":("areas",any_of("landuse",["residential","commercial","retail","industrial","institutional","civic","education","religious"]),"landuse"),
        "overview-green":("areas",both(green,area_at_least(80000)),None),
        "green":("areas",green,None),
        "overview-forest":("areas",both(forest,area_at_least(80000)),None),
        "forest":("areas",forest,None),
        "overview-water":("areas",both(water,area_at_least(25000)),None),
        "water":("areas",water,None),
        "overview-coastline":("lines",cond("natural","coastline"),"natural"),
        "coastline":("lines",cond("natural","coastline"),"natural"),
        "buildings":("areas",both(present("building"),cond("building","no","ne")),None),
        "minor-roads":("lines",any_of("highway",["residential","unclassified","living_street","service","road","pedestrian","construction"]),"highway"),
        "paths":("lines",any_of("highway",["footway","path","track","cycleway","bridleway","steps"]),"highway"),
        "overview-secondary-roads":("lines",cond("highway","secondary"),"highway"),
        "secondary-roads":("lines",any_of("highway",highway_secondary),"highway"),
        "overview-major-roads":("lines",any_of("highway",highway_major[:3]),"highway"),
        "major-roads":("lines",any_of("highway",highway_major),"highway"),
        "overview-admin-boundaries":("lines",admin,None),
        "admin-boundaries":("lines",cond("boundary","administrative"),None),
        "overview-railways":("lines",cond("railway","rail"),"railway"),
        "railways":("lines",any_of("railway",["rail","light_rail","tram","narrow_gauge","subway"]),"railway"),
        "overview-streams":("lines",cond("waterway","river"),"waterway"),
        "streams":("lines",any_of("waterway",["river","stream","canal","drain","ditch"]),"waterway"),
        "overview-places":("points",any_of("place",["country","state","region","province","city","town"]),"place"),
        "places":("points",any_of("place",["city","town","village","hamlet","suburb","quarter","neighbourhood","locality","isolated_dwelling"]),"place"),
        "trees":("points",cond("natural","tree"),"natural"),
        "poi":("points",either(any_of("amenity",["hospital","clinic","school","place_of_worship","fuel","pharmacy"]),
                             any_of("railway",["station","halt"]),any_of("tourism",["museum","hotel","attraction"]),
                             any_of("natural",["peak","spring"]),cond("man_made","water_tower")),None),
    }
    trees={key:[] for key in TABLES}
    layers=[]
    for layer in draft["layers"]:
        key=layer["id"]
        if key=="paper-color":
            layers.append(layer); continue
        if key not in specs:
            continue
        table,filter_,field=specs[key]
        style=layer["style"]
        if "feature_zoom" in style:
            if field and style["feature_zoom"]["field"]=="category":style["feature_zoom"]["field"]=field
            else:style.pop("feature_zoom")
        # No fabricated land use / material classification or label priority.
        style.pop("feature_fill",None)
        style.pop("spatial_mask",None)
        for k in ("label","point_declutter"):
            if k in style:style[k].pop("priority_field",None)
        if "civil_symbols" in style:
            # Standard tag columns/hstore have no renderer-specific kind/category.
            style["civil_symbols"]=False
        if key=="landuse":
            style["fill"]=[0.89,0.87,0.82,1]
        trees[table].append({"kind":"layer","layer_id":key,"filter":filter_})
        layers.append(layer)
    draft["layers"]=layers
    draft["catalog"]={
        "sources":[{"id":"classic-osm","title":"Картографические данные (прямое подключение)","dsn_env":"MAP_DB_DSN",
                    "tables":[{"id":key,"schema":schema,"table":table,"geometry_column":"way"} for key,table in TABLES.items()]}],
        "trees":[{"source_id":"classic-osm","table_id":key,"nodes":nodes} for key,nodes in trees.items()],
    }
    return draft
