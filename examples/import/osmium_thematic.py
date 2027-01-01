"""Optional OSMium-native regional PostGIS import, physical thematic partitions.

The retained PBF is the source of truth. This is a new presentation profile,
not a claim that different OSM parsers produce identical geometry.
"""
from __future__ import annotations
import re
import subprocess
import threading
import time
from pathlib import Path
from psycopg2 import sql

VERSION="1.18.0"
PROFILE="osmium"
PARENTS={"point":"planet_osm_point","line":"planet_osm_line","polygon":"planet_osm_polygon"}
GEOMS={"point":"Point","line":"MultiLineString","polygon":"MultiPolygon"}

# Named leaves retain one original geometry per family. Compatibility parent
# relations are partitioned tables, not copies; PostgreSQL prunes by SQL filters.
PARTITIONS={
 "point":[("osm_places",["place"]),("osm_poi",["amenity","tourism","historic","shop","office","healthcare","emergency"]),
          ("osm_point_transport",["transport","railway","highway","public_transport","aeroway"]),
          ("osm_point_nature",["natural"],[("osm_trees",["tree"]),("osm_point_nature_other",None)]),("osm_point_infrastructure",["man_made","power","barrier"]),
          ("osm_point_buildings",["building","entrance"]),("osm_point_other",None)],
 "line":[("osm_roads",["road"],[("osm_roads_major",["motorway","trunk","primary","motorway_link","trunk_link","primary_link"]),
          ("osm_roads_secondary",["secondary","tertiary","secondary_link","tertiary_link"]),
          ("osm_roads_local",["residential","living_street","service","unclassified","raceway","construction"]),
          ("osm_paths",["path","footway","cycleway","steps","track","pedestrian","corridor"]),("osm_roads_other",None)]),
         ("osm_railways",["rail"]),("osm_waterways",["waterway"]),("osm_coastlines",["coastline"]),
         ("osm_boundaries",["boundary"]),("osm_barriers",["barrier"]),("osm_line_other",None)],
 "polygon":[("osm_buildings",["building"]),("osm_building_parts",["building_part"]),("osm_landuse",["landuse"]),
            ("osm_green",["green"],[("osm_forests",["forest","wood","scrub","heath"]),("osm_green_other",None)]),
            ("osm_water",["water"]),("osm_natural",["natural"]),("osm_settlements",["place","boundary"]),
            ("osm_area_poi",["amenity","tourism","historic","leisure","shop","office","sport"]),
            ("osm_area_other",None)]}
QUARANTINE="osm_invalid_geometry"

# This refers to the bundled example styles, not a generic renderer rule.
# Parent alias remains stable; these exact leaf routes share original rows
# with overview styles; mixed filters deliberately remain on the parent.
STYLE_LEAVES={
 "landuse":"osm_landuse","rural-settlement":"osm_settlements","green":"osm_green_other",
 "forest":"osm_forests","water":"osm_water","buildings":"osm_buildings","natural-areas":"osm_natural",
 "minor-roads":"osm_roads_local","paths":"osm_paths","secondary-roads":"osm_roads_secondary",
 "major-roads":"osm_roads_major","railways":"osm_railways","streams":"osm_waterways",
 "barriers":"osm_barriers","admin-boundaries":"osm_boundaries","coastline":"osm_coastlines",
 "places":"osm_places","trees":"osm_trees",
}


def style_routes(config):
    routes={}
    parents={"areas":PARENTS["polygon"],"lines":PARENTS["line"],"points":PARENTS["point"]}
    def walk(nodes,parent,filters):
        for node in nodes:
            inherited=filters+([node["filter"]] if node.get("filter") else [])
            if node["kind"]=="group":walk(node["children"],parent,inherited)
            elif node["kind"]=="layer":
                layer=node["layer_id"]
                candidate=STYLE_LEAVES.get(layer.removeprefix("overview-"))
                routes[layer]={"parent":parent,"physical_leaf":candidate,
                               "effective_filters":inherited,
                               "route":"parent partition pruning" if candidate else "mixed parent query"}
    for tree in config["catalog"]["trees"]:
        walk(tree["nodes"],parents[tree["table_id"]],[])
    return routes


def expected_tables():
    roots=set(PARENTS.values())
    leaves={QUARANTINE}
    for parts in PARTITIONS.values():
        for item in parts:
            if len(item)==3:
                roots.add(item[0]);leaves.update(child[0] for child in item[2])
            else:leaves.add(item[0])
    return roots,leaves

def expected_edges():
    edges=set()
    for family,parts in PARTITIONS.items():
        for item in parts:
            edges.add((item[0],PARENTS[family]))
            if len(item)==3:edges.update((child[0],item[0]) for child in item[2])
    return edges


def validate_inventory(cur,schema,inventory,derived_relations=()):
    roots,leaves=expected_tables()
    indexes={QUARANTINE+"_pkey"}
    for leaf in leaves-{QUARANTINE}:
        indexes.update("ix_"+leaf+suffix for suffix in ("_way","_kind_category","_overview"))
    expected={(schema,n,"p") for n in roots}|{(schema,n,"r") for n in leaves}|{(schema,n,"i") for n in indexes}
    if set(map(tuple,inventory["relations"]))!=expected|set(derived_relations) or inventory["functions"]:
        raise RuntimeError("Unexpected thematic relation/index/function inventory")
    cur.execute("""SELECT cn.nspname,cc.relname,pn.nspname,pc.relname
        FROM pg_inherits i JOIN pg_class cc ON cc.oid=i.inhrelid
        JOIN pg_namespace cn ON cn.oid=cc.relnamespace
        JOIN pg_class pc ON pc.oid=i.inhparent
        JOIN pg_namespace pn ON pn.oid=pc.relnamespace
        WHERE cn.nspname=%s OR pn.nspname=%s""",(schema,schema))
    actual=set(cur.fetchall())
    if actual!={(schema,c,schema,p) for c,p in expected_edges()}:
        raise RuntimeError("Unexpected thematic partition attachment")


def qualified(schema,name):return sql.SQL("{}.{}").format(sql.Identifier(schema),sql.Identifier(name))


def list_clause(values):
    return sql.SQL("DEFAULT") if values is None else sql.SQL("FOR VALUES IN ({})").format(
        sql.SQL(",").join(map(sql.Literal,values)))


def create_tables(cur,schema):
    for family,parent in PARENTS.items():
        cur.execute(sql.SQL("""CREATE TABLE {} (
          id text NOT NULL, osm_id bigint NOT NULL, osm_type text NOT NULL,
          name text NOT NULL, kind text NOT NULL, category text NOT NULL,
          tags jsonb NOT NULL, label_priority integer NOT NULL, overview text NOT NULL,
          original_derived_tags jsonb NOT NULL DEFAULT '{{}}',
          way geometry({},3857) NOT NULL
        ) PARTITION BY LIST(kind)""").format(qualified(schema,parent),sql.SQL(GEOMS[family])))
        for item in PARTITIONS[family]:
            name,values=item[:2]
            suffix=sql.SQL(" PARTITION BY LIST(category)") if len(item)==3 else sql.SQL("")
            cur.execute(sql.SQL("CREATE TABLE {} PARTITION OF {} {}{}").format(
                qualified(schema,name),qualified(schema,parent),list_clause(values),suffix))
            if len(item)==3:
                for child,categories in item[2]:
                    cur.execute(sql.SQL("CREATE TABLE {} PARTITION OF {} {}").format(
                        qualified(schema,child),qualified(schema,name),list_clause(categories)))
    cur.execute(sql.SQL("""CREATE TABLE {} (export_id text PRIMARY KEY, source_geometry geometry(Geometry,4326),
                tags jsonb NOT NULL, reason text NOT NULL)""").format(qualified(schema,QUARANTINE)))


def node_index_plan(snapshot,cache_mb,max_file_bytes):
    # Sparse arrays use 16 bytes/node; memory arrays can use twice that.
    # Actual small sparse_file_array preallocates 16 MiB; reserve 64 MiB
    # extra for growth/alignment, and a 16 MiB memory floor.
    # Choose the sparse type explicitly rather than a dense high-ID array.
    n=snapshot["counts"]["nodes"]
    memory_bytes=max(n*32,16*1024**2)
    if memory_bytes<=cache_mb*1024**2:
        return "sparse_mmap_array",0
    file_bytes=n*32+64*1024**2
    if file_bytes>max_file_bytes:raise ValueError("Osmium sparse location index exceeds configured flat-node budget")
    return "sparse_file_array",file_bytes


def area_rule(t="tags"):
    # Style profile mirrors current Flex treatment of tagged closed ways.
    # SQL NULL is not true; explicitly coalesce predicates to boolean.
    keys=("building","building:part","landuse","natural","leisure","amenity","tourism","historic",
          "aeroway","man_made","sport","place","boundary","water","wetland","shop","office","healthcare")
    x=lambda k:f"{t}->>'{k}'"
    possible=" OR ".join(f"({x(k)} IS NOT NULL AND {x(k)}<>'no')" for k in keys)
    return f"""CASE WHEN {x('area')}='no' THEN false WHEN {x('area')}='yes' THEN true
      WHEN {x('highway')} IS NOT NULL OR {x('barrier')} IS NOT NULL OR {x('railway')} IS NOT NULL
           OR ({x('waterway')} IS NOT NULL AND {x('waterway')}<>'riverbank') THEN false
      WHEN {x('natural')} IN ('coastline','cliff','ridge','tree_row') THEN false
      WHEN {possible} THEN true ELSE COALESCE({x('waterway')}='riverbank',false) END"""


def first_tag(keys,t="tags"):
    return "COALESCE("+",".join(f"NULLIF({t}->>'{k}','')" for k in keys)+",'')"


CLASS_KEYS={
 "point":("place","amenity","tourism","historic","railway","natural","man_made","building","leisure","landuse","highway","barrier","public_transport","shop","office","healthcare","emergency","aeroway","power","entrance","sport"),
 "line":("highway","railway","waterway","barrier","aerialway","aeroway","power","man_made","natural","boundary","public_transport","leisure","route"),
 "polygon":("landuse","natural","amenity","leisure","tourism","historic","aeroway","man_made","railway","sport","boundary","place","power","public_transport","shop","office"),
}


def classification(family):
    specials=[]
    if family=="point":
        specials=[("tags->>'highway' IN ('bus_stop','elevator','platform','traffic_signals')","transport","tags->>'highway'")]
    elif family=="line":
        specials=[("tags->>'natural'='coastline'","coastline","'coastline'")]
    else:
        specials=[
          ("NULLIF(tags->>'building','') IS NOT NULL AND tags->>'building'<>'no'","building","tags->>'building'"),
          ("NULLIF(tags->>'building:part','') IS NOT NULL AND tags->>'building:part'<>'no'","building_part","tags->>'building:part'"),
          ("tags->>'natural' IN ('water','bay','wetland') OR tags->>'landuse' IN ('reservoir','basin') OR tags->>'waterway'='riverbank' OR tags->>'leisure'='swimming_pool' OR tags->>'amenity'='fountain'","water",first_tag(("natural","landuse","waterway","leisure","amenity"))),
          ("tags->>'natural' IN ('wood','grassland','scrub','heath','shrubbery') OR tags->>'landuse' IN ('forest','grass','meadow','recreation_ground','orchard') OR tags->>'leisure' IN ('park','garden','nature_reserve','golf_course')","green",first_tag(("natural","landuse","leisure")))]
    rules=specials+[(f"NULLIF(tags->>'{k}','') IS NOT NULL",{"highway":"road","railway":"rail"}.get(k,k) if family=="line" else k,f"tags->>'{k}'") for k in CLASS_KEYS[family]]
    return ("CASE "+" ".join(f"WHEN {cond} THEN '{kind}'" for cond,kind,cat in rules)+" ELSE 'other' END",
            "CASE "+" ".join(f"WHEN {cond} THEN {cat}" for cond,kind,cat in rules)+" ELSE '' END")


PRIORITY="""CASE WHEN kind='place' AND category IN ('city','town') THEN 100
 WHEN kind='amenity' AND category IN ('hospital','clinic') THEN 98
 WHEN kind='railway' AND category IN ('station','halt') THEN 96
 WHEN kind IN ('natural','man_made') AND category IN ('peak','spring','water_well','water_tower','lighthouse') THEN 92
 WHEN kind='place' THEN 75 WHEN kind='road' THEN CASE category WHEN 'motorway' THEN 94 WHEN 'trunk' THEN 90
 WHEN 'primary' THEN 85 WHEN 'secondary' THEN 75 WHEN 'tertiary' THEN 65 WHEN 'residential' THEN 44 ELSE 28 END
 WHEN category IN ('bench','waste_basket','bollard','kerb','tree','street_lamp','crossing','give_way') THEN 6
 WHEN COALESCE(NULLIF(tags->>'name:ru',''),NULLIF(tags->>'name','')) IS NOT NULL THEN 40 ELSE 15 END"""
OVERVIEW={
"point":"kind='place' AND category IN ('country','state','region','province','city','town') AND name<>''",
"line":"(kind='road' AND category IN ('motorway','trunk','primary','secondary')) OR (kind='rail' AND category='rail') OR (kind='waterway' AND category='river') OR kind='coastline' OR (kind='boundary' AND tags->>'admin_level' IN ('2','3','4','5','6'))",
"polygon":"(kind='landuse' AND category='farmland' AND ST_Area(way)>=150000) OR (kind IN ('green','natural') AND ST_Area(way)>=80000) OR (kind='water' AND ST_Area(way)>=25000) OR (kind NOT IN ('landuse','green','natural','water','building','boundary') AND tags->>'admin_level' IN ('2','3','4','5','6'))"}
# Preserve existing quarter style values, including evidential provenance.
QUARTER_CLASS="""CASE WHEN (a<>'' OR b<>'') AND a IN ('','yes','true','1') AND b IN ('','yes','true','1')
 AND NOT combustible THEN 'noncombustible' WHEN a='' AND b='' AND material IN
 ('brick','stone','concrete','reinforced_concrete','masonry','concrete_block') THEN 'noncombustible'
 WHEN place IN ('town','urban_type_settlement','urban-type_settlement','urban-type settlement') THEN 'urban_type'
 WHEN place IN ('village','hamlet') THEN 'rural' ELSE 'unknown' END"""
QUARTER_BASIS="""CASE WHEN (a<>'' OR b<>'') AND a IN ('','yes','true','1') AND b IN ('','yes','true','1')
 AND NOT combustible THEN 'explicit_fireproof_tag' WHEN a='' AND b='' AND material IN
 ('brick','stone','concrete','reinforced_concrete','masonry','concrete_block') THEN 'material_proxy:'||material
 WHEN place IN ('town','urban_type_settlement','urban-type_settlement','urban-type settlement','village','hamlet')
 THEN 'direct_place:'||place ELSE 'unclassified' END"""


def insert_family(cur,schema,family):
    kind,category=classification(family)
    name=first_tag(("name:ru","name","name:en","ref") if family=="line" else ("name:ru","name","name:en"))
    geom="ST_Transform(geom,3857)" if family=="point" else "ST_Multi(ST_Transform(geom,3857))"
    quarter="kind='building' OR (kind='landuse' AND category IN ('residential','commercial','retail','industrial','institutional','civic','education','religious'))"
    statement=f"""WITH selected AS (
      SELECT id,osm_id,osm_type,tags,{name} AS name,{kind} AS kind,{category} AS category,
       {geom} AS way FROM osmium_selected JOIN osmium_raw USING(export_id) WHERE family=%s AND selected AND reason IS NULL),
    normalized AS (SELECT *,trim(lower(COALESCE(tags->>'building:material',''))) material,
      trim(lower(COALESCE(tags->>'building:fireproof',''))) a,
      trim(lower(COALESCE(tags->>'fireproof',''))) b,
      trim(lower(COALESCE(tags->>'place',''))) place,
      EXISTS(SELECT 1 FROM unnest(string_to_array(lower(COALESCE(tags->>'building:material','')),';')) AS c(v)
       WHERE trim(c.v) IN ('wood','timber','plywood','osb','chipboard','wooden','log','straw','straw_bale','thatch','reed','bamboo','plastic')) combustible
      FROM selected)
    INSERT INTO {{}}(id,osm_id,osm_type,name,kind,category,tags,label_priority,overview,original_derived_tags,way)
    SELECT id,osm_id,osm_type,name,kind,category,
      CASE WHEN {quarter} THEN tags||jsonb_build_object('map:quarter_class',({QUARTER_CLASS}),'map:quarter_basis',({QUARTER_BASIS})) ELSE tags END,
      {PRIORITY},CASE WHEN {OVERVIEW[family]} THEN 'yes' ELSE 'no' END,
      CASE WHEN {quarter} THEN COALESCE((SELECT jsonb_object_agg(k,v) FROM jsonb_each(tags) AS e(k,v) WHERE k IN ('map:quarter_class','map:quarter_basis')),'{{}}'::jsonb) ELSE '{{}}'::jsonb END,way
    FROM normalized"""
    # Avoid psycopg2.SQL.format interpreting literal JSON curly braces.
    before,after=statement.split("INSERT INTO {}")
    cur.execute(sql.SQL(before+"INSERT INTO ")+qualified(schema,PARENTS[family])+sql.SQL(after),(family,))
    return cur.rowcount


def export_copy(cur,pbf,folder,index,deadline,strict=True):
    version=subprocess.check_output(["osmium","--version"],text=True,timeout=10)
    if not re.search(r"^osmium version 1\.18\.0\b",version,re.M):
        raise RuntimeError("Unexpected Osmium Tool version")
    cur.execute("CREATE TEMP TABLE osmium_raw(export_id text NOT NULL,geom geometry(Geometry,4326),tags jsonb NOT NULL) ON COMMIT DROP")
    # Keep verbose error summary separate from COPY data, no whole plaintext
    # export on disk. Strict parser errors stop immediately. Timer bounds child.
    log=Path(folder)/"osmium-export.log"
    command=["osmium","export","--no-progress","--verbose","--show-errors",
             "--output-format=pg","--add-unique-id=type_id","--index-type="+index]
    if strict:command.append("--stop-on-error")
    command.append(str(pbf))
    seconds=max(1,deadline-time.monotonic())
    with log.open("wb") as err:
        proc=subprocess.Popen(command,stdout=subprocess.PIPE,stderr=err)
        timer=threading.Timer(seconds,proc.kill);timer.start()
        try:
            cur.execute("SELECT set_config('statement_timeout',%s,true)",(str(max(1,int(seconds*1000))),))
            cur.copy_expert("COPY osmium_raw(export_id,geom,tags) FROM STDIN",proc.stdout)
            proc.stdout.close()
            if proc.wait(timeout=max(1,deadline-time.monotonic())):
                with log.open("rb") as diagnostic:
                    diagnostic.seek(max(0,log.stat().st_size-65536))
                    incomplete=re.findall(r"Found (\d+) incomplete relation\(s\)",diagnostic.read().decode(errors="replace"))
                if incomplete:raise RuntimeError(f"Osmium strict rejected {incomplete[-1]} incomplete relations; active generation preserved")
                raise RuntimeError("Osmium export failed; active generation preserved")
        finally:
            timer.cancel()
            if proc.poll() is None:proc.kill();proc.wait()
    # Read bounded tail only: strict errors fail generation; report mode
    # keeps the complete private staging log until publication.
    with log.open("rb") as f:
        f.seek(max(0,log.stat().st_size-65536));tail=f.read().decode(errors="replace")
    writes=re.findall(r"Wrote (\d+) features?\.",tail)
    errors=re.findall(r"Encountered (\d+) errors?\.",tail)
    if not writes or not errors:raise RuntimeError("Missing pinned Osmium diagnostic summary")
    cur.execute("SELECT count(*) FROM osmium_raw")
    count=cur.fetchone()[0]
    if count!=int(writes[-1]) or (strict and int(errors[-1])):raise RuntimeError("Osmium feature/error summary mismatch")
    return {"tool_version":VERSION,"exported_features":count,"export_geometry_errors":int(errors[-1])}


def materialize(cur,schema,snapshot):
    # Keep all parser output identities independently of selected presentation
    # family. Invalid/unprojectable geometry gets an explicit quarantine row.
    cur.execute("CREATE UNIQUE INDEX ON osmium_raw(export_id)")
    cur.execute(f"""CREATE TEMP TABLE osmium_candidates ON COMMIT DROP AS
      SELECT export_id,substring(export_id,2)::bigint AS encoded_id,
        CASE left(export_id,1) WHEN 'n' THEN 'point' WHEN 'w' THEN 'line' WHEN 'a' THEN 'polygon' END AS family,
        CASE WHEN geom IS NULL OR ST_IsEmpty(geom) THEN 'empty'
             WHEN NOT ST_IsValid(geom) THEN 'invalid_geometry'
             WHEN ST_YMin(geom)<-85.0511287798066 OR ST_YMax(geom)>85.0511287798066 THEN 'outside_web_mercator'
             WHEN (left(export_id,1)='n' AND ST_GeometryType(geom)<>'ST_Point') OR
                (left(export_id,1)='w' AND ST_GeometryType(geom) NOT IN ('ST_LineString','ST_MultiLineString')) OR
                (left(export_id,1)='a' AND ST_GeometryType(geom) NOT IN ('ST_Polygon','ST_MultiPolygon')) THEN 'geometry_family'
        END reason,({area_rule()}) AS area_like,
        CASE WHEN left(export_id,1)='w' THEN ST_IsClosed(geom) ELSE false END AS closed_way, tags ? 'boundary' AS boundary_tag
        FROM osmium_raw""")
    cur.execute("SELECT count(*) FROM osmium_candidates WHERE family IS NULL")
    if cur.fetchone()[0]:raise RuntimeError("Unknown Osmium identity family")
    cur.execute("CREATE UNIQUE INDEX ON osmium_candidates(export_id)")
    cur.execute("""CREATE TEMP TABLE osmium_selected ON COMMIT DROP AS
      SELECT c.*,CASE WHEN c.family='polygon' THEN
        CASE WHEN mod(c.encoded_id,2)=0 THEN 'w'||(c.encoded_id/2)::text ELSE 'r'||((c.encoded_id-1)/2)::text END
        ELSE c.export_id END id,
      CASE WHEN c.family='polygon' THEN CASE WHEN mod(c.encoded_id,2)=0 THEN c.encoded_id/2 ELSE (c.encoded_id-1)/2 END ELSE c.encoded_id END osm_id,
      CASE WHEN c.family='polygon' THEN CASE WHEN mod(c.encoded_id,2)=0 THEN 'w' ELSE 'r' END ELSE left(c.export_id,1) END osm_type,
      CASE WHEN c.reason IS NOT NULL THEN false
        WHEN c.family='point' THEN true
        WHEN c.family='line' THEN NOT(c.closed_way AND c.area_like) OR c.boundary_tag OR a.export_id IS NULL
        WHEN c.family='polygon' THEN mod(c.encoded_id,2)<>0 OR c.area_like OR l.export_id IS NULL
        ELSE false END selected
      FROM osmium_candidates c
      LEFT JOIN osmium_candidates a ON c.family='line' AND a.export_id='a'||(c.encoded_id*2)::text AND a.reason IS NULL
      LEFT JOIN osmium_candidates l ON c.family='polygon' AND mod(c.encoded_id,2)=0 AND l.export_id='w'||(c.encoded_id/2)::text AND l.reason IS NULL""")
    cur.execute(sql.SQL("INSERT INTO {} SELECT export_id,geom,tags,reason FROM osmium_selected JOIN osmium_raw USING(export_id) WHERE reason IS NOT NULL").format(qualified(schema,QUARANTINE)))
    cur.execute("SELECT reason,count(*) FROM osmium_selected WHERE reason IS NOT NULL GROUP BY reason")
    quarantine=dict(cur.fetchall())
    cur.execute("SELECT count(*) FROM osmium_selected WHERE NOT selected AND reason IS NULL")
    suppressed=cur.fetchone()[0]
    cur.execute("SELECT count(DISTINCT osm_id) FROM osmium_selected WHERE selected AND osm_type='r'")
    represented=cur.fetchone()[0]
    if represented>snapshot["counts"].get("relations",0):raise RuntimeError("Relation identity accounting mismatch")
    counts={family:insert_family(cur,schema,family) for family in PARENTS}
    # Every COPY geometry is classified into exactly one rendered family,
    # quarantine, or known alternate representation.
    cur.execute("SELECT count(*) FROM osmium_selected")
    total=cur.fetchone()[0]
    if total!=sum(counts.values())+sum(quarantine.values())+suppressed:
        raise RuntimeError("Osmium classification accounting mismatch")
    cur.execute("SELECT count(*) FROM osmium_selected WHERE selected")
    if cur.fetchone()[0]!=sum(counts.values()):raise RuntimeError("Osmium selected feature accounting mismatch")
    for parent in PARENTS.values():
        cur.execute(sql.SQL("SELECT id FROM {} GROUP BY id HAVING count(*)>1 LIMIT 1").format(qualified(schema,parent)))
        if cur.fetchone():raise RuntimeError("Duplicate original ID in one geometry family")
    return {"render_rows":counts,"quarantined_geometry":quarantine,"suppressed_alternate_representations":suppressed,
            "source_relation_count":snapshot["counts"].get("relations",0),"represented_relation_ids":represented,
            "relations_not_rendered":max(0,snapshot["counts"].get("relations",0)-represented),
            "relation_policy":"Osmium area relations only; route/other relation topology retained in original PBF, not silently synthesized",
            "tag_policy":"all exported tags; reserved derived quarter tags preserve collisions in original_derived_tags"}


def index_tables(cur,schema):
    roots,leaves=expected_tables()
    for name in sorted(leaves-{QUARANTINE}):
        table=qualified(schema,name)
        spatial="ix_"+name+"_way"
        cur.execute(sql.SQL("CREATE INDEX {} ON {} USING GiST(way)").format(sql.Identifier(spatial),table))
        cur.execute(sql.SQL("CREATE INDEX {} ON {}(kind,category)").format(sql.Identifier("ix_"+name+"_kind_category"),table))
        cur.execute(sql.SQL("CREATE INDEX {} ON {}(overview)").format(sql.Identifier("ix_"+name+"_overview"),table))
        cur.execute(sql.SQL("CLUSTER {} USING {}").format(table,sql.Identifier(spatial)))
        cur.execute(sql.SQL("ANALYZE {}").format(table))
    for root in sorted(roots):
        cur.execute(sql.SQL("ANALYZE {}").format(qualified(schema,root)))


def run(cur,schema,pbf,folder,snapshot,index,deadline,strict=True):
    create_tables(cur,schema)
    result=export_copy(cur,pbf,folder,index,deadline,strict)
    result.update(materialize(cur,schema,snapshot))
    remaining=max(1,int((deadline-time.monotonic())*1000))
    cur.execute("SELECT set_config('statement_timeout',%s,true)",(str(remaining),))
    index_tables(cur,schema)
    return result
