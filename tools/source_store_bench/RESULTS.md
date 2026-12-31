# Measured Monaco source-store comparison

Actual test, December 31, 2026. **Recommendation: preserve PostGIS as the
default editable interactive source.** Keep partitioned GeoParquet/DuckDB
for immutable/offline snapshots and benchmark it at larger scale.
ClickHouse compressed/ingested these rows well, but did not win the
measured HTTP interactive workload. This is not a rejection of a tuned
ClickHouse RowBinary adapter or a global benchmark.

## Provenance and environment

* Geofabrik Monaco OSM PBF, 710,270 bytes, SHA-256
  `9f15a769c9d95ca453044715339aa6b60498ac6715c2df13e8f0036840b47249`,
  pinned source `https://download.geofabrik.de/europe/monaco/monaco-261230.osm.pbf`.
* Real OSM storage converter output `cb372e94da5d9fe1`, 4,301 point,
  4,088 line, 2,277 polygon = **10,666 measured features**. 133 mixed
  relations retained by converter but excluded from current adapter family
  workloads. All measured IDs, canonical properties, WKB and exact intersection
  results matched, including the full extent. One invalid polygon was
  normalized identically with explicit MakeValid into GeometryCollection
  (before SHA `58f2bd01a95ece0780aeb700fd92a16e4402aa0f08324a7db38a4715de8688a4`,
  after SHA `7779278e244d00f6fb8367d5d12f650aa0c73550e3e583a022fd2815242b92fb`).
  No feature discarded. 18 centroid-home cells at z14, selected by their full
  feature extents. Source area is a small regional dataset, not the planet.
* Actual PostGIS 3.5.2 on PostgreSQL 17.12 (Debian), official **standalone**
  ClickHouse 25.8.33.6 HTTP, DuckDB 1.4.3 local query of GeoParquet 1.1.0.
  Python Shapely 2.1.2 provides a common exact-intersection verifier.
  Linux 6.18.64, Debian 13 / glibc 2.41, 9 visible logical CPUs/affinity;
  shared cloud machine with unrelated builds/load, no dedicated NVMe or
  physical cold-cache measurement.
* PostgreSQL `shared_buffers=64MB`, `max_connections=20`,
  session JIT off, parallel workers per gather 0. ClickHouse localhost
  HTTP, per-query `max_threads=1`, 64 MiB mark/uncompressed cache each,
  MergeTree `ORDER BY (cell,xmin,id)`, granularity128,
  max server memory 512 MiB, max query memory 256 MiB;
  background pool 8, max thread pool128. DuckDB threads=1,
  Zstandard 256-row groups (small regional experimental configuration).
* No production/user database, neither renderer nor vector/PNG cache used.
  Separate local disposable databases only. Official engine binaries
  installed in isolated directory, no Docker or physical GPU involved.

## Durable source size and construction (same normalized rows)

| Engine | Indexed-store build | Durable dataset bytes |
|---|---:|---:|
| PostGIS | 3.472 s | 6,430,720 |
| ClickHouse HTTP | 0.519 s | 2,240,743 active parts |
| GeoParquet/DuckDB | 0.681 s | 2,125,316 incl manifest |

ClickHouse additionally requires the 1,160-byte compact partition
manifest for this workload (new script includes it; measured active parts
were above). Payload files/indices only: excludes database catalogs,
binary installations, WAL and logs. GeoParquet used about 33% of the
PG table+GiST bytes. One separate raw PBF→storage converter measurement was
9.68 seconds elapsed, including source SHA verification, GDAL OSM decode/
topology and Parquet writing/publish; this shared preprocessing is not
included in the table. The other build durations are not osm2pgsql slim
planet-import times.

## Primary run: 19 deterministic scenarios, 9 warm samples each

All values below are **fetch full candidate IDs/properties/WKB + common
exact GEOS filter**, ms p50 / nearest-rank p95. No clipping, projection
transformation, MVT generation, tile rendering, or PNG cache.

| Scenario | Bbox → exact IDs | PostGIS | ClickHouse HTTP | GeoParquet |
|---|---:|---:|---:|---:|
| z9 dense | 10,657 → 10,657 | 865 / 3,219 | 1,647 / 4,815 | 323 / 614 |
| z12 dense | 10,657 → 10,657 | 613 / 1,639 | 1,477 / 2,872 | 231 / 258 |
| z14 dense | 6,570 → 6,570 | 324 / 667 | 947 / 2,339 | 239 / 1,117 |
| z16 dense | 1,239 → 1,226 | 54 / 1,975 | 92 / 330 | 47 / 251 |
| z18 dense | 232 → 187 | 49.9 / 1,010 | 64.4 / 796 | 63.8 / 1,234 |
| z20 dense | 96 → 55 | 24.5 / 204 | 81.0 / 508 | 38.1 / 111 |
| Entire source | 10,666 → 10,666 | 372 / 3,015 | 777 / 4,880 | 304 / 1,241 |

First-touch (new session after import, OS caches retained) aggregate median/
p95 across the 19 differently sized scenarios: PG 183/1,286 ms,
CH 31/776 ms, DuckDB 127/1,894 ms. **Not cold physical disk**; these
numbers are sensitive to query mix and opening semantics.

Independent concurrent sessions over the z14–20 mix:
12 total requests at each client count (smoke scale).

| Clients | PostGIS req/s | CH HTTP req/s | DuckDB req/s |
|---:|---:|---:|---:|
| 1 | 25.74 | 5.11 | 3.61 |
| 4 | 19.10 | 3.71 | 18.30 |
| 8 | 12.76 | 8.76 | 2.87 |

The high tails, changing host load, narrow sample and worker setup
overhead mean these numbers are **not production throughput commitments**.
The current benchmark defaults to 60 requests per concurrency tier;
the actual primary run used equivalent `--concurrency-rounds 1`.

## Second run: interleaved persistent-session recheck

Same persisted stores and exact feature data, engine order shuffled per
query, 5 repetitions. Stronger control against timing differences
from shared machine contention, but still small samples.

| Dense query | PG p50/p95 ms | CH HTTP p50/p95 ms | DuckDB p50/p95 ms |
|---|---:|---:|---:|
| z14 | 133.7 / 200.2 | 301.8 / 1,030.7 | 184.4 / 225.4 |
| z18 | 19.2 / 23.3 | 54.5 / 57.6 | 46.0 / 76.5 |
| z20 | 19.7 / 23.2 | 48.3 / 97.7 | 44.5 / 56.7 |

All three returned exactly the same geometry/property candidates and
exact retained IDs. PostGIS led on dense interactive queries in this
interleaved run, including z18/z20 in both runs. GeoParquet was close
or better on some wide queries in primary run and substantially smaller.
CH HTTP JSON+hex adds measured response expansion:

| Dense query | Canonical ID/JSON/WKB bytes | Actual CH HTTP body bytes |
|---|---:|---:|
| z14 | 3,246,640 | 4,925,396 |
| z18 | 543,580 | 989,206 |
| z20 | 489,827 | 910,153 |

Long original features span several tiles: even high-z queries can have
large returned geometry before clipping, despite low row count.
Empty sparse queries with no partition coverage took CH/DuckDB
0.02–0.07 ms because the manifest skips the engine entirely; PG actual
empty GiST queries took 0.7–1.8 ms. This measures a safe pruning
optimization, **not** SQL-engine execution time.

## Reproduction

The storage converter is invoked on a known PBF with its output directory
separate from any user store:

```bash
python examples/import/storage/import_storage.py \
  --pbf /tmp/monaco.osm.pbf --root /tmp/monaco-bench-source \
  --storage geoparquet --partition-zoom 12
```

Use the emitted generation directory and the original PBF with
`bench.py` (see README), `--repeats 9 --concurrency-rounds 1
--partition-zoom 14 --repair-invalid`. Same durable stores remain
available for read-only interleaved recheck:

```bash
python tools/source_store_bench/recheck.py \
  --generation /tmp/monaco-bench-source/GENERATION \
  --pbf /tmp/monaco.osm.pbf --stores /tmp/new-benchmark-output \
  --result /tmp/interleaved-recheck.json \
  --partition-zoom 14 --repair-invalid --repeats 5
```

Both commands use the same local `BENCH_PG_DSN` and `BENCH_CH_URL`
provided by the operator. New versions of the converter can have a
different generation ID due to recipe hash. Verify input hashes and
feature counts before treating numbers as comparable.

Actual bench and recheck result JSON (counts, hashes, timings and sizes)
were retained in the test workspace; no regional geometry or
operator data committed. Reproduce on a dedicated deployment and a
larger extract with mixed density, native query clipping/generalization,
incremental updates, cold SSD read and sustained multi-user loads before
considering a default switch or any 1 TB extrapolation.

© OpenStreetMap contributors, ODbL 1.0:
https://www.openstreetmap.org/copyright.
