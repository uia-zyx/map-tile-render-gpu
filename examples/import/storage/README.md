# Experimental PBF source storage selection

The regular example retains **PostGIS** (osm2pgsql Flex, existing indexes only).
Two optional *source storage* profiles use full decoded OSM feature geometries, not
pre-rendered PBF/MVT tiles or an additional PNG cache. They do not replace the
regular example or change its default. Both are experimental until the actual
renderer and comparable workload benchmark validate them.

* **GeoParquet + DuckDB** — local immutable GeoParquet partitions, no database
  service. DuckDB and its matching Spatial extension must be installed in the
  renderer image; no extension downloaded on request.
* **ClickHouse** — immutable revision-specific MergeTree tables, same exact
  decoded WKB/attribute rows as the GeoParquet import; write/admin credentials
  only reach the importer/service, the renderer uses a restricted SELECT-only
  reader. New example roles use readonly=2 and fixed read/result/time/memory
  limits, allowing the renderer to supply bounded session limits while denying
  writes/DDL. Existing roles are not modified; a legacy readonly=1 role without
  verified caps needs an explicit operator update or fresh test volume.
  A local GeoParquet backup is retained intentionally. This uses extra disk.

## Launch from a fresh separate store

Run commands **from `examples`**, keeping the same project name for each import
and renderer command. Set the following in a separate environment file (e.g.
`storage.env.local`, do not commit credentials), or in your shell.

```dotenv
COMPOSE_PROJECT_NAME=map-regional-storage
MAP_GENERATIONS_HOST_DIR=./store/storage-generations
MAP_PROJECTS_HOST_DIR=./store/storage-projects
MAP_CACHE_HOST_DIR=./store/storage-cache
OSM_PBF=./store/vector/region.osm.pbf
OSM_PARTITION_ZOOM=8
OSM_MAX_STORAGE_PBF_GIB=1024
# Optional known SHA-256 from the source provider:
OSM_SHA256=
# ClickHouse only; use distinct random values:
MAP_CLICKHOUSE_WRITER_PASSWORD=<strong-secret>
MAP_CLICKHOUSE_READ_PASSWORD=<different-strong-secret>
```

Create the three storage directories beforehand; do not use old PostGIS stores.
For Windows use absolute paths with forward slashes where needed. Existing
`.env` must also be loaded for unrelated renderer settings. With Compose
2.24.4+:

```sh
docker compose --env-file .env --env-file storage.env.local --project-directory . -f import/storage/compose.yml --profile geoparquet run --rm --build geoparquet-importer
docker compose --env-file .env --env-file storage.env.local -f compose.yml -f import/storage/renderer.override.yml up -d --no-build renderer-cpu
```

For ClickHouse use these replacement commands:

```sh
docker compose --env-file .env --env-file storage.env.local --project-directory . -f import/storage/compose.yml --profile clickhouse run --rm --build clickhouse-importer
docker compose --env-file .env --env-file storage.env.local -f compose.yml -f import/storage/renderer.override.yml --profile clickhouse up -d --no-build clickhouse renderer-cpu
```

Build a compatible renderer image first (from the integrated branch). The default
CPU/WGPU/CUDA runtime builds include pinned DuckDB 1.4.3 and the matching signed
Spatial extension, installed once during the image build. No extension/install
requests occur at server startup. For a minimal PostGIS-only image use the
build arg `MAP_DUCKDB_SUPPORT=0`; that image cannot serve GeoParquet sources.
The existing renderer profiles (CPU/GPU/CUDA) remain; choose only one. PostgreSQL
is not a dependency of these profiles. An independently prepared alternate
generation is selected at restart, not by changing a cache setting in Studio.
Do not start old and new processes sharing a project/cache directory or port.
ClickHouse has no host-published ports in these manifests.

## Partition and data semantics

The importer uses GDAL's OSM driver in interleaved streaming mode, retaining
its extracted full WKB EPSG:4326 geometries and all emitted OSM tags. It is not
a byte-identical osm2pgsql Flex import: topology/closed-way classification can
differ between parsers; raw untagged nodes and relation membership are not
render-ready features. Retain the original PBF as authoritative raw history.
The original file remains read-only, SHA-256 is checked before and after the
conversion. A current non-history OSM header is required. The source must have
complete member references: the GDAL driver decides which geometries can be
assembled. Mixed relations are retained in a separate relation family, **not
rendered**. No invented DEM: alternative profiles currently publish no terrain.
Some legacy derived paint attributes are not available; this is not full style
parity or Tegola compatibility. Native PNG/vector access is independent.

A feature goes exactly once into the deepest equirectangular cell at or below
the configured depth that fully contains its numeric bounding box. Y grows
northward; at zoom z, x covers [-180+x*360/2^z, -180+(x+1)*360/2^z],
y covers [-90+y*180/2^z, -90+(y+1)*180/2^z]. Features crossing a cell edge go
to its common ancestor, including z0 for world-spanning bounds. No geometry
clipping, coordinate quantization, or duplication occurs. A query considers
**every intersecting cell at every level**, inclusive on the borders, then row
bbox and exact geometry intersection. Antimeridian-spanning numeric bounds
conservatively remain in ancestors; this does not repair or wrap the source
geometry, which preserves GDAL's WKB interpretation.

Schema: feature_id string (OSM n/w/r ID), geometry_wkb binary, xmin/ymin/xmax/ymax
Float64 WGS84, properties_json string containing all extracted tags and derived
fields. Separate point/line/polygon/relation directories/tables. GeoParquet files
include 1.1 WKB metadata, ZSTD and bbox row-group statistics; the generation
manifest records every file checksum, cell, size and row count. Writers use
bounded batches and open-file limits; 1,024 GiB is an **input safety ceiling**,
not proof of a planet-scale job speed/storage guarantee. ID-ordered input can
produce many small partitions; large-world compaction/incremental replication
remain future benchmarked work. GDAL's internal spatial topology cache and the
output need sufficient free disk; ClickHouse also retains the GeoParquet backup.
No new PostGIS indexes are introduced.

An import writes a private stage then atomically renames the immutable revision
and swaps the active pointer. Failed imports do not replace the prior active
source. ClickHouse generation tables are count-verified before local publication
and grant only SELECT to the renderer role. A failed ClickHouse import may leave
unpublished tables: inspect the explicit revision and remove manually if needed;
never delete unrelated databases. An existing immutable revision is refused,
not overwritten.

## Actual proof

Local real Monaco regional PBF, GDAL 3.10.3, PyArrow 25.0.1: 10,799 extracted
features (4,301 point, 4,088 line, 2,277 polygon, 133 separate relations); 17
z12-home shards, ~1.67 MB total compressed data. 200 bbox queries compared
partition-pruned results with every row of the dataset and matched exactly;
no duplicate feature IDs within families. Python unit tests cover closed
boundaries, multiple ancestors, WKB/Unicode payload, typed filter inheritance,
and rollback preconditions. These are preparation/partition tests, not a
production-size performance benchmark. The actual isolated ClickHouse 25.8.33.6 import also succeeded for all 10,799
rows; the read-only reader returned exact WKB and JSON bytes identical to
the GeoParquet conversion, and its attempted write was rejected. Docker Compose
2.40.3 static configuration passes both import and all five renderer profiles.
A native server built from the adapter candidate exercised the actual imported
Monaco data in both engines: PNG, native PBF (52 features), 3D PNG and a
project predicate yielding an empty PNG were byte-identical across the two
sources. See [native source stores](../../../docs/native-source-stores.md).
Container CI builds and the deterministic cross-source smoke provide a separate
packaging/integration gate. This is not a full style or planet-scale benchmark.
