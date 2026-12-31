# OSM source-store benchmark (isolated research)

Compare PostGIS indexed geometry, standalone ClickHouse HTTP MergeTree,
and spatially partitioned GeoParquet + DuckDB. This is a source-fetch
benchmark, not a MVT builder, cache, renderer, or planet-scale claim.

## Run

Use disposable services/databases; never point the script at an existing user's source
database. No table deletion is performed. PostgreSQL must have the PostGIS extension
installed, and the ClickHouse local HTTP endpoint must be a dedicated fresh store
(default test user; no public listeners). Both engines accept only local endpoints
in this tool. Install the pinned client packages in an isolated Python environment.

```bash
python -m venv .venv-bench
. .venv-bench/bin/activate
pip install -r tools/source_store_bench/requirements.txt
export BENCH_PG_DSN='host=127.0.0.1 port=5432 dbname=rustmap_source_bench user=postgres'
export BENCH_CH_URL='http://127.0.0.1:8123'
python tools/source_store_bench/bench.py \
  --generation /path/to/actual/osm-storage-generation \
  --pbf /path/to/original.osm.pbf \
  --out /path/to/new/output \
  --partition-zoom 14 --repair-invalid --repeats 9 --clients 1 4 8
```

The `--generation` is the output of the OSM storage converter, with a
`manifest.json` and `geoparquet/{point,line,polygon,relation}/*.parquet`.
Every measured part is checked against its manifest count, byte length and
SHA-256, and the original PBF hash is verified too. Mixed relations stay
in the input as a separately reported family; they are excluded here because
the current source adapters cannot render them. The optional
`--fixture` reads an existing `examples/scene3d/prepare.py` output
instead, but measures only its selected actual feature layers, not synthetic
terrain/background, vehicles, or the complete original PBF.

The input is immutable. Output must be a new directory. Without
`--repair-invalid`, invalid geometry is rejected; with it, GEOS MakeValid
normalizes the exact same row for all three stores and records before/after
hashes and type. No invalid feature is silently removed. Python client
requirements deliberately include optional chDB; `--engines clickhouse`
measures the embedded ClickHouse engine, **not** HTTP or server concurrency.

## Equivalence and measurement

* Lossless little-endian 2D WKB and canonical JSON properties, stable family-specific
  IDs; a candidate digest includes lengths and contents of every ID, WKB and JSON.
* PostGIS uses its GiST index and an exact double bounding-box predicate; its
  separate native ST_Intersects result is checked against the common GEOS oracle.
* ClickHouse uses ordered MergeTree with WKB String and bbox scalars. GeoParquet
  stores WKB, GeoParquet 1.1.0 metadata (default CRS84, longitude then latitude),
  Zstandard row groups, and per-feature bbox covering fields. DuckDB performs
  spatial-cell and bbox filtering over those data files in native SQL.
* The two file/cell-based paths store every feature **once**, assigned to its
  centroid cell. Selection uses the full extent of all stored feature bboxes per
  cell, not a nominal cell rectangle, so long spanning geometries are never lost.
  A production globally indexed/partition-bounded manifest is not benchmarked;
  this modest manifest is loaded in process. Large or elongated features can
  cause extra candidate reads.
* All engines return the same candidate WKB + properties, followed by the same
  client-side exact GEOS intersection with the requested tile bbox. Both exact
  candidate digest and exact returned IDs are checked for every timed request.
  GEOS filtering is part of `fetch_exact`; hash verification is outside timing.
  This deliberately avoids comparing approximate bounding boxes to exact geometry
  or a single engine's SQL-native MVT output to another's raw feature payload.
* Selected deterministic workload includes XYZ z9/12/14/16/18/20 sparse,
  median and dense tile samples and the whole measured source extent. The sample
  ranking uses actual candidate counts, not measured latencies. Sparse can be an
  empty tile. Long features can span several tiles. The full extent checks that
  no rows were lost. Some small-region low-zoom tiles coincide; see query
  coordinates and counts in the result rather than treating them as independent.
* First-touch latency is the first query in a newly opened session **after import**,
  with the operating-system disk cache left intact; not an SSD cold-start claim.
  Warm latency repeats every query in a randomized order using a persistent
  session. p95 uses the nearest-rank method. Independent 1/4/8 client connections
  replay the z14–20 mix; the whole-run throughput includes setup and candidate
  validation, not just engine execution. `--concurrency-rounds 5` (default)
  yields 60 requests per client-count tier overall; use 1 for a quicker smoke.
* Durable dataset bytes are the actual PostGIS table+index, ClickHouse active
  on-disk parts plus the partition manifest, and GeoParquet files plus manifest.
  They exclude unrelated database/system catalog space, process binaries, and
  WAL/log/runtime deployment overhead. Report these separately if measuring
  production storage. Import time starts from identical already-extracted
  normalized features, includes writing the indexed/partitioned store, but does
  not include the common PBF conversion. The output files contain counts, hashes
  and timing only (no features or operator credentials).
* The official standalone ClickHouse HTTP path uses JSONEachRow with hex WKB;
  the client decodes it back to canonical WKB. It is not the same transport as
  PostgreSQL binary adaptation or direct local DuckDB. This is an intentional
  comparison of deployable source paths; report payload and HTTP response bytes
  separately. A tuned RowBinary transport may differ substantially.

Run focused tests:

```bash
cd tools/source_store_bench
python -m unittest -q test_bench
```

Do not infer a 1 TB, global-import, update/replication, multi-tenant, or
end-to-end rendering speed from a Monaco run. Measure the actual production
query mix, SQL joins, edit/update workflows, storage and peak memory with
a representative large extract before selecting a default. See the project
universality contract: source storage, cache and renderer are separate stages.
OpenStreetMap data © contributors, ODbL 1.0:
https://www.openstreetmap.org/copyright. No PBF/Parquet binaries committed.

See [RESULTS.md](RESULTS.md) for the actual measured regional benchmark
and the interleaved read-only recheck. The recheck uses the same durable
stores built by the primary run; it does not recreate or mutate them.

See [TUNING.md](TUNING.md) for controlled follow-up experiments on
ClickHouse HTTP RowBinary and the GeoParquet layout. These are source
fetch experiments, not ready tile-cache or rendering claims.
