#!/usr/bin/env python3
"""Read-only measured comparison of already-built isolated example profiles."""
import argparse
import hashlib
import json
import math
import random
import statistics
import time
from pathlib import Path
import psycopg2
from psycopg2 import sql,extensions
from osmium_thematic import PARENTS,qualified


def filter_sql(node):
    if node["op"] in ("and","or"):
        parts=[filter_sql(c) for c in node["children"]]
        joiner=sql.SQL(" AND " if node["op"]=="and" else " OR ")
        return sql.SQL("({})").format(joiner.join(q for q,_ in parts)),sum((p for _,p in parts),[])
    if node["column"] not in ("kind","category","overview") or node["op"] not in ("eq","ne"):
        raise ValueError("unrecognized example filter")
    return sql.SQL("{} {} %s").format(sql.Identifier(node["column"]),sql.SQL("=" if node["op"]=="eq" else "<>")),[node["value"]]


def tile_bbox(lon,lat,z):
    n=2**z;x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
    a=lambda v:v/n*360-180
    b=lambda v:math.degrees(math.atan(math.sinh(math.pi*(1-2*v/n))))
    return a(x),b(y+1),a(x+1),b(y)


def fetch(c,schema,table,bounds,filters):
    pieces=[filter_sql(f) for f in filters]
    where=sql.SQL(" AND ").join([q for q,_ in pieces] or [sql.SQL("TRUE")])
    query=sql.SQL("""WITH b AS (SELECT ST_Transform(ST_MakeEnvelope(%s,%s,%s,%s,4326),3857) AS geom)
      SELECT id,ST_AsEWKB(way),tags::text,name,kind,category,label_priority,overview
      FROM {} CROSS JOIN b WHERE way && b.geom AND ST_Intersects(way,b.geom) AND {}""").format(qualified(schema,table),where)
    t=time.perf_counter();c.execute(query,[*bounds,*sum((p for _,p in pieces),[])])
    rows=c.fetchall();ms=(time.perf_counter()-t)*1000
    digest=hashlib.sha256()
    for row in sorted(rows,key=lambda x:x[0]):
        digest.update(row[0].encode());digest.update(bytes(row[1]));digest.update(json.dumps(row[2:],ensure_ascii=False).encode())
    return ms,len(rows),digest.hexdigest()


def stats(values):
    return {"p50_ms":round(statistics.median(values),3),"p95_ms":round(sorted(values)[math.ceil(len(values)*.95)-1],3)}


def run(args):
    dsn=extensions.parse_dsn(args.dsn)
    if dsn.get("host") not in ("127.0.0.1","localhost") or dsn.get("dbname") in (None,"postgres","template0","template1"):
        raise ValueError("use a dedicated local test database")
    generation=json.loads(args.osmium_manifest.read_text())
    old=json.loads(args.flex_manifest.read_text())
    schemas=["map_region_"+x["generation"] for x in (generation,old)]
    if not all(s.startswith("map_region_") and len(s)==27 and all(c in "0123456789abcdef" for c in s[11:]) for s in schemas):
        raise ValueError("invalid managed generation schema")
    routes=generation["osmium"]["style_routes"]
    jobs=[]
    for layer in ("buildings","landuse","forest","water","major-roads","minor-roads","paths","railways","streams","places","trees","overview-major-roads","overview-forest","other-areas","misc-lines","poi"):
        if layer not in routes:continue
        route=routes[layer]
        for z in (14,18):
            jobs.append((layer+"@z"+str(z),route,tile_bbox(7.43,43.74,z)))
    for family,parent in PARENTS.items():
        jobs.append(("wide_"+family,{"parent":parent,"physical_leaf":None,"effective_filters":[]},tuple(generation["snapshot"]["actual_node_bbox"])))
    data={name:{"osm_parent":[],"osm_leaf":[],"flex":[]} for name,_,_ in jobs}
    counts={};digests={};parity={}
    with psycopg2.connect(args.dsn) as conn:
        conn.set_session(readonly=True)
        with conn.cursor() as cur:
            for parent in PARENTS.values():
                cur.execute(sql.SQL("SELECT id,ST_AsEWKB(way),name,kind,category,label_priority,overview,tags FROM {}").format(qualified(schemas[0],parent)))
                a={r[0]:r[1:] for r in cur.fetchall()}
                cur.execute(sql.SQL("SELECT id,ST_AsEWKB(way),name,kind,category,label_priority,overview,tags FROM {}").format(qualified(schemas[1],parent)))
                b={r[0]:r[1:] for r in cur.fetchall()}
                shared=set(a)&set(b)
                parity[parent]={"osmium":len(a),"flex":len(b),"shared":len(shared),"only_osmium":len(set(a)-set(b)),
                    "only_flex":len(set(b)-set(a)),"shared_exact_ewkb":sum(bytes(a[k][0])==bytes(b[k][0]) for k in shared),
                    "shared_styles_exact":sum(a[k][1:6]==b[k][1:6] for k in shared),
                    "shared_old_tags_contained":sum(all(a[k][6].get(x)==v for x,v in b[k][6].items()) for k in shared)}
            for rep in range(-1,args.repeats):
                order=list(jobs);random.Random(311+rep).shuffle(order)
                for name,route,bounds in order:
                    searches=[("osm_parent",schemas[0],route["parent"]),("flex",schemas[1],route["parent"])]
                    if route["physical_leaf"]:searches.append(("osm_leaf",schemas[0],route["physical_leaf"]))
                    random.Random(rep+97).shuffle(searches)
                    results={key:fetch(cur,schema,table,bounds,route["effective_filters"]) for key,schema,table in searches}
                    if "osm_leaf" in results and results["osm_leaf"][1:]!=results["osm_parent"][1:]:
                        raise AssertionError("style leaf does not equal parent "+name)
                    if rep>=0:
                        counts[name]={key:v[1] for key,v in results.items()}
                        digests[name]={key:v[2] for key,v in results.items()}
                        for key,v in results.items():data[name][key].append(v[0])
            result={"parity":parity,"counts":counts,"digests":digests,"latency":{name:{k:stats(v) for k,v in modes.items() if v} for name,modes in data.items()}}
    args.out.write_text(json.dumps(result,indent=2))
    print("PASS exact leaf vs parent digests; different parser coverage reported",args.out)


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--dsn",required=True)
    p.add_argument("--osmium-manifest",type=Path,required=True)
    p.add_argument("--flex-manifest",type=Path,required=True)
    p.add_argument("--out",type=Path,required=True)
    p.add_argument("--repeats",type=int,default=5)
    a=p.parse_args()
    if a.out.exists() or not 1<=a.repeats<=30:p.error("new output and 1..30 repeats required")
    run(a)
