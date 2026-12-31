#!/usr/bin/env python3
"""Isolated source-store comparison on a real, prepared regional OSM fixture."""
import argparse
import concurrent.futures
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import random
import statistics
import time

# Only measured, PBF-derived feature collections -- exclude illustrative assets
# and derived terrain/background. Geometry and stored properties are as prepared.
SOURCE_LAYERS = (
    "buildings", "coastlines", "forest", "lamps", "major-roads", "minor-roads",
    "parks", "paths", "rock", "streams", "trees", "urban", "water",
)


def canonical(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def sha(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def xyz(lon, lat, zoom):
    n = 2 ** zoom
    lat = max(-85.0511287798066, min(lat, 85.0511287798066))
    return max(0, min(n-1, int((lon+180) / 360*n))), max(0, min(n-1, int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)))


def tile_bbox(z, x, y):
    n = 2 ** z
    lon = lambda a: a / n * 360 - 180
    lat = lambda a: math.degrees(math.atan(math.sinh(math.pi*(1-2*a/n))))
    return lon(x), lat(y+1), lon(x+1), lat(y)


def overlap(a,b):
    return a[0] <= b[2] and a[2] >= b[0] and a[1] <= b[3] and a[3] >= b[1]


def envelope(items):
    return [min(b[0] for b in items), min(b[1] for b in items),
            max(b[2] for b in items), max(b[3] for b in items)]


def rows_for_fixture(fixture, part_zoom, repair_invalid=False):
    import shapely
    from shapely.geometry import shape
    manifest = json.loads((fixture / "manifest.json").read_text())
    source = manifest["source"]["osm"]
    raw = fixture / "source" / source["file"]
    if sha(raw) != source["sha256"]:
        raise ValueError("PBF checksum differs from prepared manifest")
    rows = []
    repaired = []
    counts = {}
    files = {}
    for layer in SOURCE_LAYERS:
        file = fixture / "data" / (layer + ".geojson")
        if not file.exists():
            continue
        files[layer] = sha(file)
        data = json.loads(file.read_text())
        counts[layer] = len(data["features"])
        for i, feature in enumerate(data["features"]):
            g = shape(feature["geometry"])
            # Neither skip nor repair invalid data silently.
            if g.is_empty or g.has_z:
                raise ValueError(f"{layer}:{i}: empty or non-2D geometry")
            if not g.is_valid:
                if not repair_invalid:
                    raise ValueError(f"{layer}:{i}: invalid geometry; opt in to identical MakeValid normalization")
                before = shapely.to_wkb(g, byte_order=1)
                g = shapely.make_valid(g)
                if g.is_empty or not g.is_valid:
                    raise ValueError(f"{layer}:{i}: invalid geometry remains after normalization")
                repaired.append(dict(id=f"{layer}:{i:08d}", before_sha256=hashlib.sha256(before).hexdigest(),
                    after_sha256=hashlib.sha256(shapely.to_wkb(g,byte_order=1)).hexdigest(),
                    after_type=g.geom_type))
            b = tuple(g.bounds)
            x, y = xyz((b[0]+b[2])/2,(b[1]+b[3])/2,part_zoom)
            cell = f"{x:07d}_{y:07d}"
            rows.append(dict(id=f"{layer}:{i:08d}", layer=layer,
                             props=canonical(feature.get("properties") or {}),
                             wkb=shapely.to_wkb(g, byte_order=1), b=b, cell=cell, geom=g))
    if not rows:
        raise ValueError("no PBF-derived features")
    return rows, dict(pbf_sha256=source["sha256"], pbf_bytes=raw.stat().st_size,
                      source_files_sha256=files, layer_counts=counts, bbox=manifest["bbox"],
                      repaired_invalid=repaired,
                      note="Prepared selected tags/geometry, not all raw OSM entities or tags")


def rows_for_generation(generation, pbf, part_zoom, repair_invalid=False):
    """Read the actual storage importer output and verify every listed source part."""
    import pyarrow.parquet as pq
    import shapely
    m=json.loads((generation/"manifest.json").read_text())
    source=m["snapshot"]
    if sha(pbf)!=source["sha256"]:
        raise ValueError("PBF checksum differs from storage-generation manifest")
    rows=[]; repaired=[]; counts={}; actual_hashes={}; seen=set()
    for entry in m["files"]:
        rel=Path(entry["path"])
        if rel.is_absolute() or ".." in rel.parts:
            raise ValueError("unsafe source part")
        layer=rel.parts[0]
        if layer not in ("point","line","polygon"):
            continue # retained mixed relation family is explicitly unsupported by adapters
        path=generation/"geoparquet"/rel
        if path.stat().st_size!=entry["bytes"] or sha(path)!=entry["sha256"]:
            raise ValueError("source part checksum mismatch")
        actual_hashes[str(rel)]=entry["sha256"]
        records=pq.read_table(path).to_pylist()
        if len(records)!=entry["rows"]:raise ValueError("source part count mismatch")
        counts[layer]=counts.get(layer,0)+len(records)
        for record in records:
            identity=layer+":"+record["feature_id"]
            if identity in seen:
                raise ValueError("duplicate identity: "+identity)
            seen.add(identity)
            g=shapely.from_wkb(record["geometry_wkb"])
            declared=tuple(record[k] for k in ("xmin","ymin","xmax","ymax"))
            if g.is_empty or g.has_z or tuple(g.bounds)!=declared:
                raise ValueError("geometry/bbox/CRS dimensionality mismatch "+identity)
            if not g.is_valid:
                if not repair_invalid:raise ValueError("invalid source geometry "+identity)
                before=shapely.to_wkb(g,byte_order=1)
                g=shapely.make_valid(g)
                if g.is_empty or not g.is_valid:raise ValueError("failed MakeValid "+identity)
                repaired.append(dict(id=identity,before_sha256=hashlib.sha256(before).hexdigest(),
                    after_sha256=hashlib.sha256(shapely.to_wkb(g,byte_order=1)).hexdigest(),after_type=g.geom_type))
            b=tuple(g.bounds)
            x,y=xyz((b[0]+b[2])/2,(b[1]+b[3])/2,part_zoom)
            rows.append(dict(id=identity,layer=layer,props=canonical(json.loads(record["properties_json"])),
                             wkb=shapely.to_wkb(g,byte_order=1),b=b,cell=f"{x:07d}_{y:07d}",geom=g))
    if not rows or any(counts.get(k)!=m["feature_counts"][k] for k in ("point","line","polygon")):
        raise ValueError("wrong source feature count")
    return rows,dict(pbf_sha256=source["sha256"],pbf_bytes=pbf.stat().st_size,
        bbox=envelope([r["b"] for r in rows]),source_files_sha256=actual_hashes,layer_counts=counts,
        excluded_relations=m["feature_counts"].get("relation",0),repaired_invalid=repaired,
        note="Actual storage importer point/line/polygon output; mixed relations retained but excluded from current source adapters")

def partitions(rows):
    groups = {}
    for row in rows:
        groups.setdefault(row["cell"], []).append(row)
    return {cell: (envelope([r["b"] for r in group]), group)
            for cell, group in sorted(groups.items())}


def exact_ids(records, bbox):
    import shapely
    from shapely.geometry import box
    region = box(*bbox)
    result = []
    for fid, props, wkb in records:
        if shapely.intersects(shapely.from_wkb(wkb), region):
            result.append(fid)
    return sorted(result)


def digest(records):
    h = hashlib.sha256()
    for fid, props, wkb in sorted(records):
        for value in (fid.encode(), props.encode(), bytes(wkb)):
            h.update(len(value).to_bytes(8, "little"))
            h.update(value)
    return h.hexdigest()


def expected(rows,b):
    candidates = [(r["id"], r["props"], r["wkb"]) for r in rows if overlap(r["b"], b)]
    return dict(count=len(candidates), payload_bytes=sum(len(i.encode())+len(p.encode())+len(w) for i,p,w in candidates), digest=digest(candidates), exact_ids=exact_ids(candidates,b))


def file_size(path):
    return sum(p.stat().st_size for p in path.rglob("*") if p.is_file())


class Postgis:
    label = "postgis"
    def __init__(self, path, dsn, groups, threads):
        import psycopg
        info=psycopg.conninfo.conninfo_to_dict(dsn)
        if info.get("host") not in ("127.0.0.1","localhost") or info.get("dbname") in (None,"postgres","template0","template1"):
            raise ValueError("use a dedicated local test database, not production/default databases")
        self.psycopg, self.dsn = psycopg, dsn
        self.path = path
        self.conn = None
    def connect(self):
        c = self.psycopg.connect(self.dsn, autocommit=True)
        c.execute("SET jit=off; SET max_parallel_workers_per_gather=0")
        return c
    def build(self, rows):
        with self.connect() as c:
            # Explicit new DB required; do not overwrite or drop any table.
            if c.execute("SELECT to_regclass('bench_features')").fetchone()[0]:
                raise RuntimeError("bench_features already exists; choose a fresh isolated database")
            c.execute("CREATE EXTENSION IF NOT EXISTS postgis")
            c.execute("CREATE TABLE bench_features (id text NOT NULL, props text NOT NULL, geom geometry(Geometry,4326) NOT NULL)")
            with c.cursor().copy("COPY bench_features(id,props,geom) FROM STDIN") as writer:
                for r in rows:
                    # PostGIS input accepts standard WKB hex with explicit SRID.
                    writer.write_row((r["id"],r["props"],"SRID=4326;"+r["wkb"].hex()))
            c.execute("CREATE INDEX bench_features_gist ON bench_features USING gist(geom)")
            c.execute("ANALYZE bench_features")
            self.version = c.execute("SELECT version(), postgis_full_version()").fetchone()
            self.bytes = c.execute("SELECT pg_total_relation_size('bench_features')").fetchone()[0]
    def open(self):
        self.conn = self.connect()
        return self.conn
    def close(self,c):
        c.close()
    def query(self,c,b):
        x1,y1,x2,y2 = b
        # Indexed native geometry bbox (float32 index is conservatively rounded).
        # Exact double bounds remove any index false-positive candidates.
        result=c.execute("""
          SELECT id, props, ST_AsBinary(geom,'NDR')
          FROM bench_features
          WHERE geom && ST_MakeEnvelope(%s,%s,%s,%s,4326)
            AND ST_XMin(geom)<=%s AND ST_XMax(geom)>=%s
            AND ST_YMin(geom)<=%s AND ST_YMax(geom)>=%s
        """,(x1,y1,x2,y2,x2,x1,y2,y1)).fetchall()
        return [(i,p,bytes(g)) for i,p,g in result]
    def native_exact(self,c,b):
        return sorted(x[0] for x in c.execute(
            "SELECT id FROM bench_features WHERE ST_Intersects(geom, ST_MakeEnvelope(%s,%s,%s,%s,4326))",b).fetchall())


class Clickhouse:
    label = "clickhouse_embedded"
    def __init__(self, path, dsn, groups, threads):
        from chdb.session import Session
        self.Session=Session
        self.path = path
        self.groups = groups
        self.threads = threads
        self.session = None
    @staticmethod
    def quote(s):
        return "'" + str(s).replace("\\","\\\\").replace("'","\\'") + "'"
    def build(self,rows):
        # Actual persistent MergeTree in chDB (official embedded ClickHouse).
        with self.Session(str(self.path)) as session:
            session.query("""
              CREATE TABLE bench_features (id String, props String, wkb String,
                  cell String, xmin Float64, ymin Float64, xmax Float64, ymax Float64)
              ENGINE=MergeTree ORDER BY (cell,xmin,id) SETTINGS index_granularity=128
            """)
            # Parameterized import via local JSONEachRow, not interpolation of feature values.
            rp = self.path.parent / "ch-import.jsonl"
            try:
                with rp.open("w") as out:
                    for r in rows:
                        out.write(canonical(dict(id=r["id"],props=r["props"],wkb=r["wkb"].hex(),
                                            cell=r["cell"], xmin=r["b"][0], ymin=r["b"][1],
                                            xmax=r["b"][2], ymax=r["b"][3]))+"\n")
                session.query(f"""INSERT INTO bench_features SELECT id,props,unhex(wkb),cell,xmin,ymin,xmax,ymax
                  FROM file({self.quote(rp.resolve())},'JSONEachRow',
                  'id String, props String, wkb String, cell String, xmin Float64, ymin Float64, xmax Float64, ymax Float64')""")
                session.query("OPTIMIZE TABLE bench_features FINAL")
                session.query("SYSTEM FLUSH LOGS")
                self.version = str(session.query("SELECT version()", "CSV")).strip()
            finally:
                rp.unlink(missing_ok=True)
        self.bytes=file_size(self.path)
    def open(self):
        return self.Session(str(self.path))
    def close(self,c):
        c.close()
    def query(self,c,b):
        cells=[cell for cell,(bound,_) in self.groups.items() if overlap(bound,b)]
        if not cells: return []
        x1,y1,x2,y2=b
        # Bounds and cells are computed internally, numeric/validated by workload.
        cell_expr=",".join(self.quote(cell) for cell in cells)
        query=f"""SELECT id,props,hex(wkb) AS wkb FROM bench_features
          WHERE cell IN ({cell_expr}) AND xmin<={x2!r} AND xmax>={x1!r}
          AND ymin<={y2!r} AND ymax>={y1!r} SETTINGS max_threads={self.threads}"""
        result=str(c.query(query,"JSONEachRow"))
        return [(row["id"],row["props"],bytes.fromhex(row["wkb"]))
                for row in map(json.loads,result.splitlines())]

class ClickhouseHTTP(Clickhouse):
    label="clickhouse_http"
    def __init__(self,path,dsn,groups,threads):
        import urllib.parse
        from http.client import HTTPConnection
        self.HTTPConnection=HTTPConnection
        u=urllib.parse.urlsplit(dsn)
        if u.scheme!="http" or u.hostname not in ("127.0.0.1","localhost") or u.path not in ("","/"):
            raise ValueError("require dedicated local test ClickHouse URL")
        self.host,self.port=u.hostname,u.port or 8123
        self.groups,self.threads=groups,threads
        self.path=path
    def open(self):
        return self.HTTPConnection(self.host,self.port,timeout=60)
    @staticmethod
    def request(c,sql,data=b""):
        body=sql.encode()+b"\n"+data
        c.request("POST","/",body=body,headers={"Content-Type":"text/plain; charset=utf-8"})
        r=c.getresponse(); result=r.read()
        if r.status!=200:raise RuntimeError("ClickHouse HTTP "+str(r.status)+": "+result[:1000].decode(errors="replace"))
        return result
    def build(self,rows):
        c=self.open()
        try:
            self.request(c,"""CREATE TABLE bench_features (id String, props String, wkb String, cell String,
                xmin Float64, ymin Float64, xmax Float64, ymax Float64)
                ENGINE=MergeTree ORDER BY (cell,xmin,id) SETTINGS index_granularity=128""")
            lines=[canonical(dict(id=r["id"],props=r["props"],wkb=r["wkb"].hex(),cell=r["cell"],
                xmin=r["b"][0],ymin=r["b"][1],xmax=r["b"][2],ymax=r["b"][3])) for r in rows]
            self.request(c,"""INSERT INTO bench_features SELECT id,props,unhex(wkb),cell,xmin,ymin,xmax,ymax
                FROM input('id String, props String, wkb String, cell String, xmin Float64, ymin Float64, xmax Float64, ymax Float64') FORMAT JSONEachRow""",
                ("\n".join(lines)+"\n").encode())
            self.request(c,"OPTIMIZE TABLE bench_features FINAL")
            self.bytes=int(self.request(c,"SELECT sum(bytes_on_disk) FROM system.parts WHERE database=currentDatabase() AND table='bench_features' AND active FORMAT TSVRaw"))
            self.version=self.request(c,"SELECT version() FORMAT TSVRaw").decode().strip()
            self.path.mkdir()
            manifest=self.path/"partitions.json"
            manifest.write_text(canonical({cell:extent for cell,(extent,_) in self.groups.items()}))
            self.bytes+=manifest.stat().st_size
        finally:self.close(c)
    def query(self,c,b):
        cells=[cell for cell,(bound,_) in self.groups.items() if overlap(bound,b)]
        if not cells:
            self.last_wire_bytes=0
            return []
        x1,y1,x2,y2=b
        cell_expr=",".join(self.quote(cell) for cell in cells)
        query=f"""SELECT id,props,hex(wkb) AS wkb FROM bench_features
          WHERE cell IN ({cell_expr}) AND xmin<={x2!r} AND xmax>={x1!r}
          AND ymin<={y2!r} AND ymax>={y1!r} SETTINGS max_threads={self.threads} FORMAT JSONEachRow"""
        wire=self.request(c,query)
        self.last_wire_bytes=len(wire)
        result=wire.decode()
        return [(r["id"],r["props"],bytes.fromhex(r["wkb"])) for r in map(json.loads,result.splitlines())]


class Parquet:
    label = "geoparquet_duckdb"
    def __init__(self, path, dsn, groups, threads):
        import duckdb
        self.duckdb = duckdb
        self.path = path
        self.groups = groups
        self.threads = threads
    def build(self,rows):
        import pyarrow as pa
        import pyarrow.parquet as pq
        self.path.mkdir()
        for cell,(extent,items) in self.groups.items():
            items=sorted(items,key=lambda r:(r["b"][0],r["id"]))
            schema=pa.schema([
                ("id",pa.string()), ("props",pa.string()), ("geometry",pa.binary()),
                ("bbox",pa.struct([("xmin",pa.float64()),("ymin",pa.float64()),
                                   ("xmax",pa.float64()),("ymax",pa.float64())]))
            ],metadata={b"geo":canonical({"version":"1.1.0","primary_column":"geometry","columns":{
                "geometry":{"encoding":"WKB","geometry_types":sorted({r["geom"].geom_type for r in items}),
                            "bbox":extent,"covering":{"bbox":{k:["bbox",k] for k in ("xmin","ymin","xmax","ymax")}}}
            }}).encode()})
            data=pa.Table.from_pylist([dict(id=r["id"],props=r["props"],geometry=r["wkb"],
                     bbox=dict(zip(("xmin","ymin","xmax","ymax"),r["b"]))) for r in items],schema=schema)
            pq.write_table(data,self.path/(cell+".parquet"),compression="zstd",row_group_size=256)
        (self.path/"partitions.json").write_text(canonical({cell:extent for cell,(extent,_) in self.groups.items()}))
        self.bytes=file_size(self.path)
        self.version=self.duckdb.__version__
    def open(self):
        c=self.duckdb.connect(":memory:")
        c.execute(f"SET threads={self.threads}")
        # Preserve WKB binary from GeoParquet reader, use exact shared GEOS predicate after fetch.
        c.execute("SET enable_geoparquet_conversion=false")
        return c
    def close(self,c):
        c.close()
    def query(self,c,b):
        files=[str(self.path/(cell+".parquet")) for cell,(bound,_) in self.groups.items() if overlap(bound,b)]
        if not files:return []
        x1,y1,x2,y2=b
        return [(i,p,bytes(g)) for i,p,g in c.execute(
            """SELECT id,props,geometry FROM read_parquet(?)
            WHERE bbox.xmin<=? AND bbox.xmax>=? AND bbox.ymin<=? AND bbox.ymax>=?""",
            (files,x2,x1,y2,y1)).fetchall()]


def workload(rows,bounds):
    # Tile density ranked using actual source bbox candidates (not sample
    # selection from performance outcomes). Fixed seed creates reproducible requests.
    rng=random.Random(9344)
    result=[]
    for z in (9,12,14,16,18,20):
        tiles=set()
        # sample feature-centred tiles throughout actual region, plus corners.
        for r in rng.sample(rows,min(150,len(rows))):
            a=r["b"]
            tiles.add(xyz((a[0]+a[2])/2,(a[1]+a[3])/2,z))
        for lon,lat in ((bounds[0],bounds[1]),(bounds[2],bounds[3])):
            tiles.add(xyz(lon,lat,z))
        ranked=[]
        for x,y in sorted(tiles):
            b=tile_bbox(z,x,y)
            count=sum(overlap(r["b"],b) for r in rows)
            ranked.append((count,x,y,b))
        ranked.sort()
        selections=[("sparse",ranked[0]),("median",ranked[len(ranked)//2]),("dense",ranked[-1])]
        for category,(count,x,y,b) in selections:
            result.append(dict(name=f"z{z}-{category}",zoom=z,x=x,y=y,bbox=b,
                               oracle=expected(rows,b),category=category))
    result.append(dict(name="wide-source",zoom=None,x=None,y=None,bbox=bounds, oracle=expected(rows,bounds),category="wide"))
    return result


def percentile(values,p):
    return sorted(values)[math.ceil(len(values)*p)-1]


def stats(values):
    return dict(n=len(values),p50_ms=round(statistics.median(values),3),
                p95_ms=round(percentile(values,.95),3),max_ms=round(max(values),3))


def validate_and_time(engine,c,item):
    t=time.perf_counter()
    records = engine.query(c,item["bbox"])
    fetched=(time.perf_counter()-t)*1000
    exact=exact_ids(records,item["bbox"])
    total=(time.perf_counter()-t)*1000
    oracle=item["oracle"]
    if len(records)!=oracle["count"] or digest(records)!=oracle["digest"] or exact!=oracle["exact_ids"]:
        raise AssertionError(f"{engine.label}: output mismatch for {item['name']}")
    return fetched,total


def benchmark(engine,rows,items,repeats,clients,concurrency_rounds):
    t=time.perf_counter()
    engine.build(rows)
    build_s=time.perf_counter()-t
    # first-touch = first query in fresh session after import; OS disk cache
    # not flushed. Full cold-storage benchmark is intentionally not claimed.
    first=[]
    for item in items:
        t=time.perf_counter()
        c=engine.open()
        opened=(time.perf_counter()-t)*1000
        try:
            fetched,total=validate_and_time(engine,c,item)
            if isinstance(engine,Postgis) and engine.native_exact(c,item["bbox"])!=item["oracle"]["exact_ids"]:
                raise AssertionError("PostGIS native exact predicate mismatch")
            first.append(dict(name=item["name"],open_ms=round(opened,3),fetch_ms=round(fetched,3),total_ms=round(total,3),http_response_bytes=getattr(engine,"last_wire_bytes",None)))
        finally:engine.close(c)
    c=engine.open()
    by={item["name"]:[] for item in items}
    try:
        for r in range(repeats):
            ordered=list(items); random.Random(r+5544).shuffle(ordered)
            for item in ordered:
                by[item["name"]].append(validate_and_time(engine,c,item))
    finally:engine.close(c)
    warm={name:dict(fetch=stats([x[0] for x in v]),fetch_exact=stats([x[1] for x in v])) for name,v in by.items()}
    multi={}
    if not isinstance(engine,Clickhouse) or isinstance(engine,ClickhouseHTTP):
        # chDB single-path session restriction means this is intentionally not
        # a ClickHouse-server concurrency benchmark.
        jobs=[q for q in items if q["zoom"] in (14,16,18,20)]*concurrency_rounds
        for n in clients:
            def worker(i):
                c=engine.open()
                try:
                    return [validate_and_time(engine,c,q)[1] for q in jobs[i::n]]
                finally:engine.close(c)
            t=time.perf_counter()
            with concurrent.futures.ThreadPoolExecutor(max_workers=n) as pool:
                timings=sum(pool.map(worker,range(n)),[])
            elapsed=time.perf_counter()-t
            multi[str(n)]=dict(**stats(timings),requests_per_second=round(len(timings)/elapsed,2))
    return dict(version=engine.version,build_s=round(build_s,3),bytes=engine.bytes,
                first_touch=first,warm=warm,multiuser=multi,
                concurrency_limitation="embedded chDB single session; native-server concurrency not measured" if type(engine) is Clickhouse else None)


def run(args):
    if not (1<=args.repeats<=100 and 1<=args.partition_zoom<=22 and 1<=args.threads<=8):
        raise ValueError("invalid repeat/partition/thread limits")
    args.out.mkdir(parents=True,exist_ok=False)
    if args.generation:
        rows,source=rows_for_generation(args.generation,args.pbf,args.partition_zoom,args.repair_invalid)
    else:
        rows,source=rows_for_fixture(args.fixture,args.partition_zoom,args.repair_invalid)
    groups=partitions(rows)
    items=workload(rows,source["bbox"])
    result=dict(source=source,row_count=len(rows),partition_zoom=args.partition_zoom,partition_count=len(groups),
                hardware=dict(platform=platform.platform(),cpu_count=os.cpu_count(),
                              cpu_affinity=len(os.sched_getaffinity(0)) if hasattr(os,"sched_getaffinity") else None),
                repeats=args.repeats,threads=args.threads,concurrency_rounds=args.concurrency_rounds,workloads=[
                    {**item,"oracle":{**item["oracle"],"exact_ids":len(item["oracle"]["exact_ids"])}} for item in items],
                engines={},measurement="first-touch session warm OS; persistent bytes; fetch + common client GEOS exact predicate, SHA/count equality outside timing")
    classes={"postgis":Postgis,"clickhouse":Clickhouse,"clickhouse-http":ClickhouseHTTP,"parquet":Parquet}
    for key in args.engines:
        print("starting",key,flush=True)
        try:
            engine=classes[key](args.out/key,args.ch_url if key=="clickhouse-http" else args.dsn,groups,args.threads)
            result["engines"][key]=benchmark(engine,rows,items,args.repeats,args.clients,args.concurrency_rounds)
            print("finished",key,result["engines"][key]["build_s"],"s",flush=True)
        except Exception as e:
            result["engines"][key]={"error":f"{type(e).__name__}: {e}"}
            print("FAILED",key,e,flush=True)
        finally:
            (args.out/"result.json").write_text(json.dumps(result,indent=2))
    return 1 if any("error" in val for val in result["engines"].values()) else 0


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    source_group=p.add_mutually_exclusive_group(required=True)
    source_group.add_argument("--fixture",type=Path)
    source_group.add_argument("--generation",type=Path)
    p.add_argument("--pbf",type=Path,help="original PBF when --generation used")
    p.add_argument("--ch-url",default=os.getenv("BENCH_CH_URL","http://127.0.0.1:8123"))
    p.add_argument("--out",required=True,type=Path,help="new output directory; must not exist")
    p.add_argument("--dsn",default=os.getenv("BENCH_PG_DSN"),help="isolated disposable local database; do not use production")
    p.add_argument("--engines",nargs="+",choices=("postgis","clickhouse","clickhouse-http","parquet"),default=["postgis","clickhouse-http","parquet"])
    p.add_argument("--partition-zoom",type=int,default=12)
    p.add_argument("--repair-invalid",action="store_true",help="normalize invalid features identically using MakeValid, record hashes")
    p.add_argument("--repeats",type=int,default=7)
    p.add_argument("--threads",type=int,default=1)
    p.add_argument("--clients",type=int,nargs="+",default=[1,4,8])
    p.add_argument("--concurrency-rounds",type=int,default=5,help="independent-client repeats across z14–20 workload")
    a=p.parse_args()
    if a.generation and not a.pbf:p.error("--generation requires --pbf")
    if "postgis" in a.engines and not a.dsn:p.error("provide dedicated local test PG DSN via BENCH_PG_DSN")
    if any(not (1<=n<=8) for n in a.clients):p.error("clients must be 1..8")
    if not 1<=a.concurrency_rounds<=30:p.error("concurrency rounds must be 1..30")
    raise SystemExit(run(a))
