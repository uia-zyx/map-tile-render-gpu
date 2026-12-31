"""Benchmark-only DuckDB worker protocol candidate, not production entry point."""
import collections
import json
import os
from pathlib import Path
import struct
import sys
import duckdb

MAX_ROWS=20000
MAX_WIRE=32*1024*1024
CACHE_SIZE=32
mode=sys.argv[1]
CACHE=mode in ("cached-json","cached-binary")
BINARY=mode in ("binary","cached-binary")
cache=collections.OrderedDict()

db=duckdb.connect(":memory:",config={"threads":"2","memory_limit":"256MB"})
db.execute("SET enable_progress_bar=false")
db.execute("SET autoinstall_known_extensions=false")
db.execute("SET autoload_known_extensions=false")
extension=Path(os.environ["MAP_DUCKDB_SPATIAL_EXTENSION"]).resolve(strict=True)
if extension.name!="spatial.duckdb_extension" or not extension.is_file():
    raise ValueError("invalid configured Spatial extension")
db.execute("LOAD '"+str(extension).replace("'","''")+"'")

def stamp(paths):
    result=[]
    for path in paths:
        s=os.stat(path)
        result.append((path,s.st_dev,s.st_ino,s.st_size,s.st_mtime_ns,s.st_ctime_ns))
    return tuple(result)


def schema_for(paths,generation):
    key=(generation,stamp(paths)) if CACHE else None
    if key is not None and key in cache:
        cache.move_to_end(key)
        return cache[key]
    schema=dict((r[0],r[1]) for r in db.execute(
        "DESCRIBE SELECT * FROM read_parquet(?, hive_partitioning=false)",[paths]).fetchall())
    required={"feature_id","geometry_wkb","xmin","ymin","xmax","ymax","properties_json"}
    if not required.issubset(schema):return None
    dtype=schema["geometry_wkb"]
    if dtype.startswith("GEOMETRY"):geometry="geometry_wkb"
    elif dtype in ("BLOB","WKB_BLOB"):geometry="ST_GeomFromWKB(geometry_wkb)"
    else:return None
    if key is not None:
        cache[key]=geometry;cache.move_to_end(key)
        while len(cache)>CACHE_SIZE:cache.popitem(last=False)
    return geometry


def read(request):
    paths=request["paths"]
    if not isinstance(paths,list) or not paths or len(paths)>1024:
        return None,"budget"
    geom=schema_for(paths,request.get("generation"))
    if geom is None:return None,"schema"
    # Exact same native SQL and property predicate, only serialization differs.
    wkb="ST_AsWKB("+geom+")"
    if not BINARY:wkb="hex("+wkb+")"
    sql=("SELECT CAST(feature_id AS VARCHAR), "+wkb+", CAST(properties_json AS VARCHAR) "
         "FROM read_parquet(?, hive_partitioning=false) WHERE "
         "xmin<=? AND xmax>=? AND ymin<=? AND ymax>=? AND ("+request["predicate"]+") "
         "AND ST_Intersects("+geom+", ST_MakeEnvelope(?,?,?,?)) LIMIT 20001")
    b=request["bbox"]
    q=db.execute(sql,[paths,b[2],b[0],b[3],b[1],*request["params"],*b])
    output=[];wire=0;packet=bytearray(b"\x00\x00\x00\x00\x00")
    while True:
        batch=q.fetchmany(128)
        if not batch:break
        for row in batch:
            if len(output)>=MAX_ROWS and not BINARY:return None,"budget"
            if BINARY:
                if not isinstance(row[0],str) or not isinstance(row[1],bytes) or not isinstance(row[2],str):
                    return None,"schema"
                if wire>=MAX_ROWS:return None,"budget"
                fields=(row[0].encode("utf-8"),row[1],row[2].encode("utf-8"))
                n=sum(4+len(v) for v in fields)
                if len(packet)+n>MAX_WIRE:return None,"budget"
                for f in fields:packet.extend(struct.pack("<I",len(f)));packet.extend(f)
                wire+=1
            else:
                if any(not isinstance(value,str) for value in row):return None,"schema"
                wire+=len(json.dumps(row,ensure_ascii=True,separators=(",",":")))+1
                if wire>MAX_WIRE-1024:return None,"budget"
                output.append(row)
    if BINARY:
        struct.pack_into("<I",packet,1,wire)
        return packet,None
    return output,None

for line in sys.stdin:
    try:out,error=read(json.loads(line))
    except duckdb.OutOfMemoryException:out,error=None,"budget"
    except Exception:out,error=None,"query"
    if BINARY:
        if error:out=b"\x01"+error.encode("ascii")
        sys.stdout.buffer.write(struct.pack("<I",len(out)))
        sys.stdout.buffer.write(out);sys.stdout.buffer.flush()
    else:
        response={"ok":False,"code":error} if error else {"ok":True,"rows":out}
        print(json.dumps(response,ensure_ascii=True,separators=(",",":")),flush=True)
