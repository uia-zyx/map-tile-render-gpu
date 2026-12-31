# Alternate source-store tuning (not tile-cache tuning)

Follow-up to [RESULTS.md](RESULTS.md), December 31, 2026.
Same actual 10,666 normalized Monaco point/line/polygon feature rows,
same PBF SHA-256 `9f15a769c9d95ca453044715339aa6b60498ac6715c2df13e8f0036840b47249`,
same original WKB and canonical JSON and feature IDs (one invalid source
geometry explicitly normalized as in the baseline). Every measurement
checks a lossless candidate digest and/or the exact returned geometry
and attribute digest. No tile cache, simplification, clipping, dropped
fields or geometry reconstruction. **PostGIS stays the default.**

## ClickHouse: binary HTTP transport

Official standalone ClickHouse 25.8.33.6. Compare the same persisted
MergeTree, same SQL bbox predicate and partition list, one persistent
connection per format. Only change `SELECT id, props, hex(wkb)
FORMAT JSONEachRow` to `SELECT id, props, wkb FORMAT RowBinary`.
The actual output of the latter is three non-null String fields per
record; each field is unsigned LEB128 length followed by raw bytes.
Lossless UTF-8 conversion for ID and attributes; WKB is not decoded
as text. This benchmark uses a bounds-checked Python parser; the
production Rust adapter should separately test its own caps, malformed
responses, trailing/truncated rows, cancellation, and geometry parity.

Nine real requests (median/dense at z14/16/18/20 plus full region),
seven warm repetitions interleaved randomly. Same query result in both.

| Query | JSON wire bytes | RowBinary wire bytes | JSON fetch p50 ms | RowBinary fetch p50 ms |
|---|---:|---:|---:|---:|
| z14 dense | 4,925,396 | 3,274,258 | 363.8 | 161.5 |
| z16 dense | 1,757,217 | 1,052,434 | 83.8 | 44.1 |
| z18 dense | 989,206 | 544,610 | 82.1 | 45.5 |
| z20 dense | 910,153 | 490,292 | 66.4 | 52.7 |
| Full extent | 7,425,497 | 5,018,348 | 563.4 | 177.3 |

The fetch+common client exact GEOS p50 also improves on all nine:
z14 dense 478.5→305.9 ms, z18 dense 93.0→50.3 ms,
z20 dense 81.5→62.8 ms, full extent 793.6→312.1 ms.
Nearest-rank p95 was noisy; z20 medians improved but several individual
tail samples were worse. Do not equate transport gains with universal
rendering throughput. This binary route removes JSON/hex expansion:
roughly 33–46% fewer bytes in representative dense requests.

**Recommendation:** use actual RowBinary after bounded native parser
and end-to-end route tests; preserve exact bbox, source filter, row limits
and local geometry intersection. No ClickHouse default switch from this
result. Source table is unchanged; no reimport needed for transport.

## GeoParquet: generic layout sweep

Ten layouts plus previous z14 nested bbox baseline. Three interleaved
repeats over the same nine queries. Scalar bbox columns, GeoParquet
1.1.0 covering metadata, one original feature per home partition.
Centroid assignment uses full partition extent, and covering assignment
uses the deepest cell fully containing a feature; long features go to
an ancestor. No clipping or duplication.

Generic combined-family XYZ experiment, not the current converter's
family-separated equirectangular layout:

| Layout | Bytes | Partitions | Dense z14 files | Dense z18 files |
|---|---:|---:|---:|---:|
| Previous nested z14 | 2,125,316 | 18 | 7 | 5 |
| z14 centroid, 256 rows/ZSTD/xmin | 2,124,200 | 18 | 7 | 5 |
| z14 covering, 256 rows/ZSTD/xmin | 1,993,364 | 16 | 4 | 3 |
| z14 covering, 1,024 rows/ZSTD/Morton | 1,755,233 | 16 | 4 | 3 |
| z14 covering, 128 rows/ZSTD/Morton | 2,194,221 | 16 | 4 | 3 |
| z14 covering, 256 rows/Snappy/Morton | 2,476,172 | 16 | 4 | 3 |
| z16 covering, 256 rows/ZSTD/xmin | 2,129,983 | 59 | 24 | 4 |

In this generic combined-family test, z14 covering + 1,024-row ZSTD
Morton groups led the dense four-query fetch-median sum. Versus the
previous nested layout, z14/z18/z20 dense fetch p50 68.2/63.3/22.8 ms
→26.9/19.2/6.6 ms. Entire source 71.8→50.4 ms fetch median.
All candidate full-extent and partial tile digests matched.
ZSTD/1,024 rows smaller than 128-row groups or tested Snappy candidate.

Two finalists also ran native DuckDB Spatial `ST_Intersects` vs matching
client GEOS output (exact property/WKB payload digest, not only IDs).
For ZSTD/Morton winner native exact p50 z14 82.2 vs client 89.1 ms;
whole source 162.8 vs 339.6 ms; z20 19.0 vs 11.8 ms (slower).
Do not claim universal improvement from pushing exact geometry to SQL;
the actual adapter already uses native Spatial and exact predicates.

## Production-like layout confirmation

Actual converter uses **family-separated equirectangular containing-home
cells**, source-stream order, 8,192-row pending batches and a 64 MiB pending
byte flush limit, max32 open writers; Parquet ZSTD, dictionary only on
feature_id. Default partition max zoom is z8; operator can set z12 etc.

Rebuilt the same normalized source data in matching family directories,
equirectangular containing-home partitioning and dictionary policy.
Single compact part per family+cell for this experiment, native
DuckDB 1.4.3 Spatial extension SQL exact intersections, same full original
geometry/attributes. Five randomized interleaved repetitions.
This compact reconstruction does not reproduce large-import LRU
fragmentation, or guarantee a streaming sort across batches.

| Layout / pruning | Bytes | Parts | Dense z14 p50/p95 | Dense z18 p50/p95 | Dense z20 p50/p95 |
|---|---:|---:|---:|---:|---:|
| z8, 8192/input, nominal | 1,514,726 | 7 | 86.3/271.2 | 42.2/88.0 | 42.3/58.1 |
| z12, 8192/input, nominal | 1,590,403 | 15 | 94.4/223.3 | 31.1/80.4 | 50.0/84.1 |
| z12 same files, actual extent | 1,590,403 | 15 | 51.1/89.7 | 34.6/63.5 | 37.5/46.5 |
| z12, 1024/Morton, nominal | 1,662,239 | 15 | 93.8/143.6 | 38.2/287.9 | 35.2/92.3 |
| z14, 8192/input, nominal | 1,739,490 | 35 | 53.2/150.6 | 34.3/91.6 | 37.4/56.2 |
| z14, 1024/Morton, nominal | 1,771,228 | 35 | 58.1/147.9 | 69.5/126.1 | 37.9/1337.9 |
| z14 same files, actual extent | 1,771,228 | 35 | 53.0/145.2 | 27.0/109.5 | 36.8/45.6 |
| z14, 256/Morton, nominal | 1,914,224 | 35 | 89.5/135.3 | 56.3/112.3 | 52.0/171.9 |
| z16, 1024/Morton, nominal | 2,498,703 | 161 | 232.9/529.2 | 46.5/82.7 | 44.2/172.9 |

Actual-extent pruning on same z14 files reduced dense z14 file fanout
25→17, dense z18 16→9, z20 unchanged at11. Exact query digests and
coverage identical. For z12 the measured dense query file counts were
unchanged (10/7/7), despite timing fluctuation; do not attribute its
p50 differences to pruning if the file list is identical.
The z16 compact layout opened108 files for dense z14 and 161 for the
whole source, a clear overpartitioning cost on this tiny region.

Metadata max uncompressed row-group encoded bytes (not measured
process RSS or absolute memory cap): z12/8192 input 2,370,058 B vs
z12/1024 Morton 824,300 B, z14/8192 input 875,629 B vs z14/1024
Morton 538,285 B, z8/8192 input 2,482,267 B. A large single geometry
can dominate even a 256-row group; bound bytes as well as row counts.

**Recommendation:** keep existing z8 default, containing-home policy
and ZSTD. z12 or z14 is a useful explicit regional option; no evidence
to make Morton/1,024 or z14 a universal default. The conservative
actual per-part bbox sidecar is a better low-risk opportunity for
large sparse cells: compute from all rows while writing, include in
validated immutable generation metadata; if missing use nominal
containing cell, **never** an extent guessed from samples. Keep
cross-boundary geometries in eligible ancestor cells, and retain every
original attribute and complete WKB. Bounded batch-local Morton
ordering and smaller row groups can remain optional experiments; do
not represent a local per-batch sort as a globally sorted dataset.

At TB-scale, no throughput extrapolation is measured. A world-size
installation needs an indexed hierarchical manifest (not scanning all
file names or all in-memory feature envelopes per request), a bounded
open-file set, deterministic compaction/retention, byte-targeted
row-group and file limits rather than a fixed rows-only policy,
large-feature handling, and actual read amplification and peak memory
measurements. The tiny test produced median files 12–23KB across these
layouts; copying that physical size to a planet would cause excessive
metadata/open calls. Preserve complete source geometry; compact
spatially adjacent immutable groups in a verified atomic generation,
not by deleting source data.

## Reproduce

Use the same pinned PBF and generation, local CH HTTP store built by
`bench.py`, official preinstalled DuckDB Spatial extension, and fresh
output paths.

```bash
python tools/source_store_bench/tune.py \
  --generation /path/to/GENERATION --pbf /path/to/monaco.osm.pbf \
  --out /tmp/rowbinary-test --clickhouse-only \
  --ch-url http://127.0.0.1:8123 --repair-invalid --repeats 7
python tools/source_store_bench/tune.py \
  --generation /path/to/GENERATION --pbf /path/to/monaco.osm.pbf \
  --out /tmp/parquet-test --baseline /path/to/primary-output/parquet \
  --spatial-extension /path/to/spatial.duckdb_extension \
  --repair-invalid --repeats 3
python tools/source_store_bench/tune_import_layout.py \
  --generation /path/to/GENERATION --pbf /path/to/monaco.osm.pbf \
  --out /tmp/import-layout-test --spatial-extension /path/to/spatial.duckdb_extension \
  --repair-invalid --repeats 5
cd tools/source_store_bench && python -m unittest -q test_bench test_tune
```

All timings are shared-host regional observations; not physical
cold disk or production throughput. No downloaded OSM features,
GeoParquet artifacts or user data committed.

## Actual persistent DuckDB worker IPC (additional experiment)

The real `src/data/native_store_worker.py` validates the selected
Parquet schema with DESCRIBE on every query, executes exact native Spatial
SQL, converts WKB to hex and sends a JSON line over the persistent pipe.
Compared that actual script to test-only copies with (a) bounded schema
cache, (b) binary framed response retaining per-query DESCRIBE, and
(c) both. Same z12 family-separated equirectangular dataset from above,
same per-request path set, native `ST_Intersects`, predicate TRUE,
two DuckDB threads and 256MB memory limit like the real worker.
Five randomized interleaved persistent-process repeats; exact all-row
payload digests including geometry and attributes matched the oracle.
Aggregate or line-family requests, no Rust rendering.

| Aggregate request | JSON body bytes | Binary framed bytes | Actual JSON p50 ms | Binary + DESCRIBE p50 ms | Cached binary p50 ms |
|---|---:|---:|---:|---:|---:|
| z14 dense | 4,859,949 | 3,325,489 | 415.0 | 120.9 | 316.4 |
| z16 dense | 1,661,775 | 1,015,577 | 100.4 | 145.0 | 112.3 |
| z18 dense | 486,026 | 273,702 | 63.5 | 44.3 | 29.4 |
| z20 dense | 406,855 | 220,804 | 88.7 | 38.7 | 33.1 |
| Whole source | 7,321,012 | 5,101,489 | 652.8 | 340.3 | 411.5 |

Examples of p95 actual JSON → binary+DESCRIBE: dense z14
1060→129 ms, z18 261→82 ms, z20 120→79 ms, whole source
1159→844 ms; high shared-host variance, z16 p50 worse and p95
254→247 ms. Line-specific z18 352,201→188,619 B and z20
321,413→170,942 B. Cache-only JSON p50 inconsistent:
z20 88.7→39.7 ms, whole source 652.8→840.3 ms,
z16 100.4→129.5 ms. **Do not skip schema validation**
or claim widespread cache gains from this small run.

The measured binary prototype uses u32 little-endian payload length,
status byte (0 success/1 error), u32 row count for success, then
three fields each u32 length + raw ID, WKB and UTF-8 property JSON.
Bounds-check header, 32 MiB response, 20,000 rows, individual fields,
strict trailing/truncated detection; fixed error codes only. No
partial successful responses when budget exceeded. Existing request
JSON remains typed and parameter-bound. This is a private benchmark
prototype, not production worker/Rust code; the production adapter
must independently validate IPC versioning, bounded read time,
child crashes, cancellation and full source/PNG/PBF parity before
adopting it. Binary with per-request DESCRIBE is the simplest first
candidate. If schema cache later proves useful, restrict to verified
immutable generation, selected path list and per-file identity,
size, mtime/ctime stamps; bounded LRU. Never trust a stale cached
schema across source replacement or generation switch.

Reproduce with the actual worker from the same revision and the
family-separated layout built by the previous experiment:

```bash
python tools/source_store_bench/tune_worker.py \
  --generation /path/to/GENERATION --pbf /path/to/monaco.osm.pbf \
  --layout /tmp/import-layout-test/eq_z12_rg8192_input \
  --original-worker src/data/native_store_worker.py \
  --spatial-extension /path/to/spatial.duckdb_extension \
  --out /tmp/worker-test.json --zoom 12 --repair-invalid --repeats 5
```

Actual worker SHA-256 for this measurement:
`ce9605c11c3e2528956edc9fb0053e1dd980384fd177dc75c86516cd43d0d113`.
An independently optimized worker
with a different protocol requires updating the harness rather than
assuming compatibility.

Optional actual Spatial cache invalidation test:
`MAP_DUCKDB_SPATIAL_EXTENSION=/path/to/spatial.duckdb_extension
python -m unittest -q test_worker_schema` from this directory. The
test verifies that replacement at the same path changes the stamp
and causes a fresh schema check; invalid replacement returns schema
error rather than old cached success. This passed on the actual
v1.4.3 Spatial extension.
