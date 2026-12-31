# Experimental PBF source storage selection

The regular example uses **PostGIS**, with pinned Osmium Tool 1.18.0 for new PBF imports. Both alternative storage profiles use the same pinned Osmium Tool decoder; no GDAL OSM driver or osm2pgsql is used for new alternatives.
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
# Same report/fail policy as the managed Osmium import:
OSM_OSMIUM_ERROR_POLICY=report
OSM_ALT_OSMIUM_CACHE_MB=1024
OSM_ALT_OSMIUM_THREADS=2
OSM_MAX_FLAT_NODES_GIB=256
OSM_STORE_RESERVE_GIB=1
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

New imports use official **Osmium Tool 1.18.0** (`osmium export --output-format=pg
--add-unique-id=type_id`) exclusively for raw PBF extraction and current ordered
snapshot validation. PostgreSQL text-COPY escaping is decoded exactly; the
EPSG:4326 SRID words are removed from EWKB without changing coordinates or
topology. GDAL/OGR is only used for standard WKB format/GEOS geometry validation,
bbox and projected overview-area calculations, never for opening an OSM PBF.
Closed-way alternate representations are selected with the same managed Osmium
rules and original n/w/r IDs. A bounded-cache, temporary on-disk SQLite metadata
queue delays only ambiguous paired shapes. Derived quarter classifications
preserve any original reserved tag collision in `original_derived_tags`, and
all other emitted raw tags remain intact.

The source file remains read-only, SHA-256 verified before and after the
conversion. Keep the original PBF: untagged nodes and relation membership are
not render-ready features. Osmium exports area relations, not arbitrary route
or mixed relation geometry. Report mode (default) records exact exported/error
counts, represented/unrendered relation counts, and invalid geometry quarantine.
An absent diagnostic is not evidence that no relation is incomplete. Set
`OSM_OSMIUM_ERROR_POLICY=fail` to stop on Osmium errors, including incomplete
relation diagnostics from strict mode, preserving the previous active generation.
The report and its checksummed Osmium diagnostics/log are stored with each
generation (`manifest.json`, `osmium-diagnostics.json`, `osmium-export.log`).
No mixed relation geometry is invented; unrendered topology remains in the raw
PBF. Valid-bbox quarantined features retain complete WKB and raw tags in a
separate non-rendered family; invalid/empty bounds go to a checksummed JSONL
diagnostic instead of fabricated coordinates. No invented DEM: alternative
profiles publish no terrain. This is not arbitrary style or Tegola compatibility.

A feature goes exactly once into the deepest equirectangular cell at or below
the configured depth that fully contains its numeric bounding box. Y grows
northward; at zoom z, x covers [-180+x*360/2^z, -180+(x+1)*360/2^z],
y covers [-90+y*180/2^z, -90+(y+1)*180/2^z]. Features crossing a cell edge go
to its common ancestor, including z0 for world-spanning bounds. No geometry
clipping, coordinate quantization, or duplication occurs. A query considers
**every intersecting cell at every level**, inclusive on the borders, then row
bbox and exact geometry intersection. Antimeridian-spanning numeric bounds
conservatively remain in ancestors; this does not repair or wrap the source
geometry, which preserves Osmium's WKB interpretation.

Schema: feature_id string (OSM n/w/r ID), geometry_wkb binary, xmin/ymin/xmax/ymax
Float64 WGS84, properties_json string containing all extracted tags and derived
fields. Separate point/line/polygon, quarantine and legacy-empty relation directories/tables. Only the first three render. GeoParquet files
include 1.1 WKB metadata, ZSTD and bbox row-group statistics; the generation
manifest records every file checksum, cell, size and row count. Writers use
bounded batches and open-file limits; 1,024 GiB is an **input safety ceiling**,
not proof of a planet-scale job speed/storage guarantee. ID-ordered input can
produce many small partitions; large-world compaction/incremental replication
remain future benchmarked work. Osmium's bounded sparse location index, SQLite pairing queue, and output need sufficient free disk; ClickHouse also retains the GeoParquet backup. For a memory-constrained import the sparse file index is selected automatically with the same conservative estimate/reserve as the managed Osmium profile.
No new PostGIS indexes are introduced.

An import writes a private stage then atomically renames the immutable revision
and swaps the active pointer. Failed imports do not replace the prior active
source. ClickHouse generation tables are count-verified before local publication
and grant only SELECT to the renderer role. A failed ClickHouse import may leave
unpublished tables: inspect the explicit revision and remove manually if needed;
never delete unrelated databases. An existing immutable revision is refused,
not overwritten. Existing GDAL-based alternative generations stay readable and unchanged; a new explicit import produces a new Osmium revision, not an in-place migration.

## Actual proof

Real Monaco regional PBF (SHA256 `9f15a769c9d95ca453044715339aa6b60498ac6715c2df13e8f0036840b47249`),
pinned Osmium Tool 1.18.0: 12,819 exported features; 10,596 selected (4,301
point, 4,021 line, 2,274 polygon), 2,223 alternate representations suppressed,
no ordinary export geometry errors or invalid geometry quarantine. Of 354 source
relations, 62 are represented by rendered areas, 292 remain unrendered. Strict
mode correctly rejected 36 incomplete relations without replacing the active
generation; the tiny authored CI fixture similarly rejected 1 incomplete
relation. The same actual selected IDs and every kind/category/name/overview/
label_priority/full tag/collision field matched the managed PostGIS Osmium
profile exactly for all 10,596 rows. WGS84 geometry is preserved here, while
managed PostGIS stores projected EPSG:3857 geometry, so no geometry-byte
equality across those coordinate systems is claimed.

Actual isolated ClickHouse 25.8.33.6 and local GeoParquet imports produced identical
10,596 original IDs, WKB bytes, complete JSON properties and bbox doubles; the
restricted reader could not execute even a zero-row INSERT. The authored PBF
CI fixture has 2 point, 1 line, 3 polygon, 1 unrendered mixed relation, and
3 suppressed representations. Dedicated CI exercises actual imports, signed
offline Spatial queries and PNG/PBF/3D routes. Existing GDAL-generation native
HTTP proof in [native source stores](../../../docs/native-source-stores.md)
is historical, not a new Osmium end-to-end rendering claim. No 1 TB performance
or full style parity claim is made.
