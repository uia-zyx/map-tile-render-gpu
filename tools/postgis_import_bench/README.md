# OSM import layout experiment: RustMap example
Base: 80527d1. **Recommendation: leave existing osm2pgsql Flex default unchanged.** No production/source database modifications, no remote work, no extra indexes on an existing user generation.

## Verified inputs and tools
- Source: actual Geofabrik Monaco extract, 710,270 bytes, SHA-256 `9f15a769c9d95ca453044715339aa6b60498ac6715c2df13e8f0036840b47249`. OSM contributors / ODbL. PBF timestamp 2026-12-30 21:21:26 UTC. Same exact input consumed by both actual importers.
- PostgreSQL 17.12 Debian, PostGIS 3.5.2, shared_buffers 64 MiB, max_parallel_workers=2, max_parallel_workers_per_gather=0. Fresh isolated loopback cluster and database. Two importer workers, source node cache budget 256 MB (Flex), GOMAXPROCS=2 (Imposm). No changes to the existing renderer/DB.
- Actual osm2pgsql 2.1.1 from Debian package `osm2pgsql_2.1.1+ds-1_amd64.deb` SHA256 `da4feb6978f178f94d582fdadbc2f7aa1a8cb6b8eb08b2d03054aae809f37d77`; unchanged project Flex SHA256 `92167ec3d175a5b7fbe73425d9de08e9b703694694feaba95647992d0f2faa87`.
- Actual Imposm3 v0.15.0 release archive SHA256 `da678a79663fc8f52f670417ea7efc1e94fdd359166e14cb012496fd94bfb491`. Official release mapping extended with all-tag hstore and three generic geometry catch-all tables; generalized layers removed for a fair full-resolution comparison. Specialized + catch-all deliberately duplicates matching rows, visible in size. Not an apples-to-apples faster-query claim: parser features differ, geometry and style parity not established. Official release says maintenance mode.
- Official sources: [osm2pgsql Flex manual](https://osm2pgsql.org/doc/manual.html), [Imposm v0.15.0](https://github.com/omniscale/imposm3/releases/tag/v0.15.0), [Imposm mapping docs](https://imposm.org/docs/imposm3/latest/mapping.html), [PostgreSQL partitioning](https://www.postgresql.org/docs/17/ddl-partitioning.html).

## Import, size, parity

| Layout | Actual wall time in one run | Total table + index bytes | Parity |
|---|---:|---:|---|
| Current three-table Flex | 6.57 s | 4,636,672 | baseline |
| Flex + native LIST partitions built from baseline | additional 4.22 s | 5,627,904 (+21.4%) | exact |
| Native physical tables from Flex, attach parent | 3.18 + 0.36 s | 5,881,856 (+26.9%) | exact |
| Imposm specialized + catch-all | 11.38 s | 8,978,432 (+93.6%) | feature IDs differ |
| Flex + all source tags, same three table schema | 5.23 s | 5,193,728 (+12.0%) | exact geometry/style fields, old tags all retained, extra tags intentionally present |

Import timings are one run under changing shared host load. The direct/retained-all-tags runs were later/warm. Never infer cold speed gain from comparing them with first Flex import. Source is a small city, not a regional/planet performance claim.
Exact WKB+tags+fields for every Flex/partition row: 4,301 points / 4,142 lines / 2,275 polygon features. The two partition implementations preserve existing style queries via parent names `planet_osm_{point,line,polygon}`. Direct variant routes each feature exactly once according to unchanged classifier and attaches child tables; no second data-table copy. Physical partitions and indexes cost more pages.

Imposm generic catch-all ID sets compared by node/way/relation ID: point 4,298 vs 4,301; line 6,144 vs 4,142 (121 baseline IDs absent, 2,123 extra); polygon 2,375 vs 2,275 (one baseline ID absent, 101 extra). Imposm line treatment of closed ways and route/boundary relations differs. This experiment does not assert missing original raw PBF: the original is retained, and alternative parser results are not a drop-in style replacement.

## Actual warm reads
All paired benchmark queries compare exact sorted WKB result including tags, or identical native PostGIS ST_AsMVT bytes. 4 bounding boxes x z10/14/16/18, class filters roads/buildings/landcover/water/waterways/places/POI, overview, and wide/no-class queries. Interleaved order deterministic with repetitions. Direct-import comparison additionally tests arbitrary JSONB tag filters (surface and building:levels). Query time includes local client transport/fetch, not HTTP, Tegola, Rust renderer, full end-to-end rendering or actual user hardware.

| Experiment | Exact paired result count | WKB overall p50 | MVT overall p50 |
|---|---:|---:|---:|
| Copied partition compare | 960 | 2.673 → 2.641 ms | 4.925 → 5.250 ms |
| Direct native partitions compare | 768 | 2.149 → 2.296 ms | 2.096 → 2.411 ms |

Copied partition building MVT p50 14.825 → 10.473ms; direct partition building MVT 6.039 → 5.354ms. Roads MVT copied 6.057 → 6.378ms, direct 4.381 → 4.489ms. Direct arbitrary-surface MVT 5.445 → 6.170ms. Broad direct WKB lines 15.787 → 17.373ms. Actual EXPLAIN verifies partition pruning for roads and child (kind,category) bitmap index scan. However p95 varied heavily under shared-host contention, and mixed workload did not improve. Do not select only buildings result and claim whole project speed.

Existing osm2pgsql Flex already creates GiST on geometry, B-tree on kind/category and overview, clusters by geometry, ANALYZEs all 3 relations. Its safe, more compact layout remains the better default based on this evidence.

## Optional all-tag import, separate from speed
Current Flex deliberately filters source tags through an allow-list. A one-line experimental change stores all nonempty OSM tags while keeping synthetic `map:quarter_*` values reserved. Same parser and styles unchanged: exact ID, geometry EWKB, name/kind/category/overview/priority and every previously stored tag value for all 10,718 rows.
New distinct keys per geometry: +553 point, +655 line, +403 polygon (counts are per geometry, not summed as unique). Actual parameterized JSONB arbitrary-key probes found `crossing:markings` 473 points, `wikidata` 579 lines, `addr:country` 1045 polygons. Storage +557,056 bytes (12.0%). This is a useful **optional data-completeness** change, not performance acceleration. If integrated, explicit opt-in and generation identity/manifest must include mode, and document larger DB/possible more extensive public OSM metadata. Do not modify or add indexes to existing user generation. Keep existing default.

## Compatibility and next decision
The current example importer integrity rules explicitly require exactly the three physical relations and reject other relation types. Partitioned tables use relkind p/I, requiring explicit generation inventory validation, cleanup ordering with RESTRICT, read-only grants/visibility and active generation identity/access verification. Do not bypass these just to enable a slower prototype. Keep old projects, Tegola and direct SQL querying stable. A larger PBF could validate whether dense-specific layers warrant an optional partition mode; not justified by this proof.

## Reproduction artifacts

Example: `PBF_FILE=/path/to/pinned-monaco.osm.pbf IMPOSM_MAPPING=/path/to/imposm-0.15.0/mapping.json PGBIN=/path/to/postgresql/bin OSM2PGSQL=/path/to/osm2pgsql IMPOSM=/path/to/imposm bash tools/postgis_import_bench/run.sh`. Verified package digests are recorded above; install/extract only official trusted artifacts. No downloads or automatic package installs are performed.
- `candidate/flex-current.lua`, `candidate/partition-layout.sql`, `candidate/flex-direct-layout.lua`, `candidate/attach-direct-layout.sql`: tested source and schemas.
- `candidate/generate-imposm-mapping.py`: generates the tested mapping from the official Imposm v0.15.0 release mapping (Apache-2.0); no upstream mapping is copied here. Verify the release archive SHA-256 above before extraction.
- `candidate/flex-all-tags.lua`, `candidate/verify-alltags.py`: full tags proof.
- `candidate/bench.py`, `candidate/bench-direct.py`: actual query parity and latency, no mocks.
- `run.sh`: portable reproduction using a fresh disposable loopback PostgreSQL cluster only. Requires Python 3 + psycopg, PostgreSQL 17/PostGIS 3.5 + hstore, the pinned osm2pgsql and Imposm binaries and official Imposm mapping file. Set `PBF_FILE`, `IMPOSM_MAPPING`, `PGBIN`, optionally `OSM2PGSQL`, `IMPOSM`, `BENCH_PORT`; run as non-root. The PBF hash is enforced (a newer daily Monaco extract is not the measured input). Retain the output directory only as needed. Historical benchmark stages were started separately; this combined portable runner reproduces SQL/configuration, not host-load timings.
- `results/results.json`, `results/direct-results.json`, `results/alltags-results.json`, `results/*.time`: measurements with digest/EXPLAIN/feature counts. Cluster stopped after each run.
