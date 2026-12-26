# Detailed raw PostGIS parent blocks (experimental, opt-in)

`MAP_POSTGIS_PARENT_ZOOM=14`, `MAP_POSTGIS_PARENT_MAX_ZOOM=20` and
`MAP_POSTGIS_PARENT_TTL_SECS=30` enable one detailed parent band. Default is
`off`. No extra tables or index builds, no data modifications or reimport.
The parent rectangle includes the existing 1200 px shared halo. Requests
outside its provable coverage use the original parameterized indexed SQL.
Each distinct source/typed static filter in a project's immutable snapshot
has its own block; parent loads retain full native geometry selection and
all returned attributes, never source simplification or current feature zoom.
The existing zoom visibility remains in the renderer; local selection uses
exact string semantics of SQL (literal dotted attribute precedes JSON path).
At z14 the composite prefetch tries up to eight distinct enabled sources
whose visibility begins later in the band, bounded by eight seconds. They
are not painted at z14. Sources not successfully prepared are loaded on demand.

Only native EPSG:4326/3857 without configured SQL simplification is eligible.
Each accepted block is bounded to 8,000 features, 6 MiB SQL response and
8 MiB compact indexed representation, 32 entries / 16 MiB per scope and
32 MiB shared source-cache budget. The immutable encoded native envelopes
are indexed by xmin. Child selection is exact only where each eligible
geometry envelope is wholly inside the query rectangle or definitely
disjoint; ambiguous crossings or numerical boundary cases fall back to SQL.
A request whose query rectangle equals the original parent coverage needs
no further spatial predicate. No approximation or clipping of rounded
GeoJSON is used to infer child membership. Raw parent query failure or
density overflow never creates a usable cache entry. TTL bounds data age;
explicit fresh render removes the associated parent block. Project snapshots
isolate source identities, roles and filters. No SQL or secrets in cache stats.

In this isolated validation stage, enabling parent blocks bypasses ordinary
query and PNG result caches for freshness: a cached source block must not
restart a PNG's TTL. The combined version will share timestamp lineage with
the exact query cache. Opt-in mode canonicalizes feature order for both
exact and cached paths (PostGIS row order was previously unspecified);
default mode is unchanged. `/healthz.postgis_query_cache.parent` gives
load/hit/fallback/prefetch counters. The test target is
`tests/postgis_parent_cache_http_smoke.py`, using the native disposable CI DB.

## Next stages (not implemented here)

- Independent source/data generation and style revision, with raw block
  reuse after a paint/text-only edit; filter/role/source changes need a new
  key, and refresh fences old writers. The exact cache integration is a
  prerequisite for preserving correct source lineage in derived PNG caches.
- Persistent local raw vector blocks: checksum-verified atomic files with
  coverage+generation+source identity, quotas/expiry and LRU of RAM index;
  cold process validates and loads block without a DB request. No raw DSN in
  filenames or data. No claim of disk persistence in this RAM prototype.
- Exact native geometry intersection index, including crossing roads and
  polygons, with parity and native precision verification. Do not treat
  rounded WGS84 GeoJSON as native topology.
- Whole-territory configurable bands (z1–6 overview, z7–10, z11–14 detailed
  shards), budgeted subdivision, cancellable prefetch, per-source coverage
  report. Low-resolution overview is not a full-resolution child source.
  Never fetch a whole planet's raw geometry at z1.
