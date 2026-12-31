"""Actual PostGIS same-data benchmark; run after baseline/import/layout."""
import hashlib,json,math,random,statistics,time
import psycopg
from psycopg import sql

con=psycopg.connect(autocommit=True,prepare_threshold=None)
cur=con.cursor()
def fetch(query,args=()):
    cur.execute(query,args);return cur.fetchall()
def quantile(v,p):return sorted(v)[min(len(v)-1,int(len(v)*p))]
def summary(v):return {"p50_ms":statistics.median(v),"p95_ms":quantile(v,.95),"mean_ms":statistics.mean(v)}
def digest(rows):
    h=hashlib.sha256()
    for row in rows:
        h.update(repr(row).encode()+b'\n')
    return h.hexdigest()
def typed(schema,table):return sql.Identifier(schema,table)
res={}
# Whole-table exact equality, including tags, raw geometry, duplicate rows and IDs.
for geom in ("point","line","polygon"):
    t="planet_osm_"+geom
    projection=sql.SQL("id,name,kind,category,tags::text,label_priority,overview,ST_AsEWKB(way) AS wkb")
    q=sql.SQL("SELECT {} FROM {} ORDER BY id,wkb").format(projection,typed("map_region",t))
    baseline=fetch(q)
    other=fetch(sql.SQL("SELECT {} FROM {} ORDER BY id,wkb").format(projection,typed("direct_layout",t)))
    assert baseline==other,(geom,len(baseline),len(other))
    res[geom]={"exact_rows":len(baseline),"digest":digest(baseline)}
    rows=fetch(sql.SQL("SELECT kind, count(*) FROM {} GROUP BY kind ORDER BY kind").format(typed("map_region",t)))
    res[geom]["classes"]=dict(rows)

# Native class + bbox reads representative of current sources. Include broad
# scans with no kind filter to expose pruning overhead rather than selecting
# only best-case samples.
def merc(lon,lat):
    return lon*20037508.342789244/180,math.log(math.tan(math.pi/4+lat*math.pi/360))*6378137
def box(lon,lat,z):
    a,b=merc(lon,lat);step=40075016.68557849/2**z
    return (a-step/2,b-step/2,a+step/2,b+step/2)
profiles=[
("line","roads",["road"],["primary","secondary","tertiary","residential","service"],False),
("line","waterways",["waterway","coastline"],[],False),
("polygon","buildings",["building","building_part"],[],False),
("polygon","water",["water"],[],False),
("polygon","landcover",["green","natural","landuse"],[],False),
("point","places",["place"],[],False),
("point","poi",["amenity","shop","tourism"],[],False),
("line","all-lines",[],[],False),
("polygon","all-polygons",[],[],False),
("polygon","overview",["green","natural","landuse","water"],[],True),
("line","arbitrary-surface",[],[],False),
("polygon","arbitrary-levels",[],[],False),
]
jobs=[]
for n in range(4):
    lon=7.420+n*.004;lat=43.730+n*.002
    for z in [10,14,16,18]:
        for geom,name,kinds,cats,overview in profiles:
            jobs.append((geom,name,kinds,cats,overview,box(lon,lat,z),z))
def query(job,schema,mvt=False):
    geom,name,kinds,cats,overview,bounds,z=job
    t=typed(schema,"planet_osm_"+geom)
    filters=sql.SQL("way && ST_MakeEnvelope(%s,%s,%s,%s,3857)")
    args=list(bounds)
    if kinds:
        # Literal style predicate, not a generic prepared plan.
        filters+=sql.SQL(" AND kind IN ({})").format(sql.SQL(",").join(map(sql.Literal,kinds)))
    if cats:filters+=sql.SQL(" AND category IN ({})").format(sql.SQL(",").join(map(sql.Literal,cats)))
    if overview:filters+=sql.SQL(" AND overview='yes'")
    if name=="arbitrary-surface":filters+=sql.SQL(" AND tags->>'surface'='asphalt'")
    if name=="arbitrary-levels":filters+=sql.SQL(" AND tags ? 'building:levels'")
    if mvt:
        q=sql.SQL("WITH tile AS (SELECT id,name,kind,category,ST_AsMVTGeom(way,ST_MakeEnvelope(%s,%s,%s,%s,3857),4096,64,true) AS geom FROM {} WHERE {} ORDER BY id) SELECT ST_AsMVT(tile,'layer',4096,'geom') FROM tile").format(t,filters)
        args=list(bounds)+args
    else:
        q=sql.SQL("SELECT id,name,kind,category,tags::text,label_priority,overview,ST_AsEWKB(way) AS wkb FROM {} WHERE {} ORDER BY id,wkb").format(t,filters)
    return q,args

parts={}
allcases={}
random.seed(47)
# Equal result assertion on each measured query, and warm alternating order.
for mvt in (False,True):
    mode="mvt" if mvt else "wkb"
    times={s:{} for s in ("map_region","direct_layout")}
    j=jobs*2;random.shuffle(j)
    for i,job in enumerate(j):
        a,b=("map_region","direct_layout") if i%2==0 else ("direct_layout","map_region")
        outputs={}
        for schema in (a,b):
            q,args=query(job,schema,mvt)
            tick=time.perf_counter_ns();rows=fetch(q,args);delta=(time.perf_counter_ns()-tick)/1e6
            times[schema].setdefault(job[1],[]).append(delta)
            outputs[schema]=rows
        assert outputs[a]==outputs[b],(mode,job[:2],job[-1])
    allcases[mode]={s:{name:summary(v) for name,v in vals.items()}|{"ALL":summary([t for ts in vals.values() for t in ts])} for s,vals in times.items()}
res["layout_comparison"]=allcases
res["exact_query_pairs"]=len(j)*2
# Physical relation size, each child once rather than parent plus descendants.
res["sizes_bytes"]=dict(fetch("SELECT n.nspname, sum(pg_total_relation_size(c.oid))::bigint FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname IN ('map_region','direct_layout','imposm') AND c.relkind='r' GROUP BY n.nspname"))
res["imposm_tables"]={k:v for k,v in fetch("SELECT c.relname, c.reltuples::bigint FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='imposm' AND c.relkind='r' ORDER BY c.relname")}
# Parser coverage by type and ID; not geometry equivalence.
for geom,imp,prefix in (("point","all_points","n"),("line","all_lines","w"),("polygon","all_polygons","w")):
    t=typed("map_region","planet_osm_"+geom);i=typed("imposm","osm_"+imp)
    a=set(x[0] for x in fetch(sql.SQL("SELECT id FROM {}").format(t)))
    b=set(x[0] for x in fetch(sql.SQL("SELECT CASE WHEN osm_id<0 THEN 'r'||abs(osm_id)::text ELSE %s||osm_id::text END FROM {}").format(i),(prefix,)))
    res[geom]["imposm_id_coverage"]={"flex_ids":len(a),"imposm_ids":len(b),"common":len(a&b),"flex_only":len(a-b),"imposm_only":len(b-a),"flex_only_examples":sorted(a-b)[:5],"imposm_only_examples":sorted(b-a)[:5]}
    # Detect unknown custom tags that baseline's allow-list removes.
    tagnames=fetch(sql.SQL("SELECT key,count(*) FROM (SELECT skeys(tags) AS key FROM {}) q GROUP BY key ORDER BY count(*) DESC").format(i))
    res[geom]["imposm_tag_keys"]=len(tagnames)
    res[geom]["imposm_tag_top"]=tagnames[:8]
# Confirm partition pruning actual plan for a road read.
q,args=query(jobs[0],"direct_layout")
res["road_plan"]=fetch(sql.SQL("EXPLAIN (COSTS OFF) ")+q,args)
print(json.dumps(res,ensure_ascii=False,indent=2))
