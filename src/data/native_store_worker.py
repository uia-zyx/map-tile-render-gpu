"""Private persistent DuckDB Spatial source reader. No network, no operator SQL."""
import json
import os
from pathlib import Path
import sys
import duckdb

MAX_ROWS = 20000
MAX_WIRE = 32 * 1024 * 1024

try:
    db = duckdb.connect(":memory:", config={"threads": "2", "memory_limit": "256MB"})
    db.execute("SET enable_progress_bar=false")
    db.execute("SET autoinstall_known_extensions=false")
    db.execute("SET autoload_known_extensions=false")
    extension = os.environ.get("MAP_DUCKDB_SPATIAL_EXTENSION")
    if extension:
        path = Path(extension).resolve(strict=True)
        if not path.is_file() or path.name != "spatial.duckdb_extension":
            raise ValueError("invalid configured Spatial extension")
        # DuckDB verifies its signed-extension ABI; no dynamic installation.
        db.execute("LOAD '" + str(path).replace("'", "''") + "'")
    else:
        db.execute("LOAD spatial")
except Exception:
    # Rust reports a fixed diagnostic; no paths or raw driver messages.
    print('{"ok":false,"code":"unavailable"}', flush=True)
    sys.exit(1)

def read(request):
    paths = request["paths"]
    if not isinstance(paths, list) or not paths or len(paths) > 1024:
        return {"ok": False, "code": "budget"}
    schema = dict((row[0], row[1]) for row in db.execute(
        "DESCRIBE SELECT * FROM read_parquet(?, hive_partitioning=false)", [paths]
    ).fetchall())
    required = {"feature_id", "geometry_wkb", "xmin", "ymin", "xmax", "ymax", "properties_json"}
    if not required.issubset(schema):
        return {"ok": False, "code": "schema"}
    dtype = schema["geometry_wkb"]
    if dtype.startswith("GEOMETRY"):
        geometry = "geometry_wkb"
    elif dtype in ("BLOB", "WKB_BLOB"):
        geometry = "ST_GeomFromWKB(geometry_wkb)"
    else:
        return {"ok": False, "code": "schema"}
    # The predicate is generated only by the Rust typed FilterExpr compiler.
    # All caller values and the authorized local file-list are parameters.
    predicate = request["predicate"]
    sql = (
        "SELECT CAST(feature_id AS VARCHAR), hex(ST_AsWKB(" + geometry + ")), CAST(properties_json AS VARCHAR) "
        "FROM read_parquet(?, hive_partitioning=false) WHERE "
        "xmin <= ? AND xmax >= ? AND ymin <= ? AND ymax >= ? "
        "AND (" + predicate + ") "
        "AND ST_Intersects(" + geometry + ", ST_MakeEnvelope(?,?,?,?)) LIMIT 20001"
    )
    bbox = request["bbox"]
    params = [paths, bbox[2], bbox[0], bbox[3], bbox[1], *request["params"], *bbox]
    result = db.execute(sql, params)
    output = []
    wire = 0
    while True:
        batch = result.fetchmany(128)
        if not batch:
            break
        for row in batch:
            if len(output) >= MAX_ROWS:
                return {"ok": False, "code": "budget"}
            if any(not isinstance(value, str) for value in row):
                return {"ok": False, "code": "schema"}
            encoded = json.dumps(row, ensure_ascii=True, separators=(",", ":"))
            wire += len(encoded) + 1
            if wire > MAX_WIRE - 1024:
                return {"ok": False, "code": "budget"}
            output.append(row)
    return {"ok": True, "rows": output}

for line in sys.stdin:
    try:
        msg = json.loads(line)
        response = read(msg)
    except duckdb.OutOfMemoryException:
        response = {"ok": False, "code": "budget"}
    except Exception:
        response = {"ok": False, "code": "query"}
    print(json.dumps(response, ensure_ascii=True, separators=(",", ":")), flush=True)
