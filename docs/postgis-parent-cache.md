# Detailed raw PostGIS parent blocks (persistent, opt-in)

`MAP_POSTGIS_PARENT_ZOOM=14`, `MAP_POSTGIS_PARENT_MAX_ZOOM=20` and
`MAP_POSTGIS_PARENT_TTL_SECS=300` enable one detailed parent band. Default is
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
explicit fresh render invalidates the source generation and its parent blocks. Project snapshots
isolate source identities, roles and filters. No SQL or secrets in cache stats.

## Persistent source data (disk first)

Enable with `MAP_POSTGIS_PARENT_ZOOM=14`, `MAP_POSTGIS_PARENT_MAX_ZOOM=20`,
`MAP_POSTGIS_PARENT_TTL_SECS=300` (1–86400 seconds), and a nonempty
`MAP_POSTGIS_QUERY_CACHE_EPOCH` identifying the **data generation**, not paint.
The regional example automatically prefixes the validated import generation;
root operator deployment must set a data revision. `MAP_POSTGIS_PARENT_DISK_DIR`
defaults in Compose to `/app/store/cache/vector-parent-v1`, backed by
`store/cache/` or `examples/store/cache/` on the host. A private managed
child directory (0700), one process lock and `MAP_POSTGIS_PARENT_DISK_MAX_MIB`
(512 default, 16–16384) protect the store. Public viewer mode disables it.
Unavailable or unsafe directory means online queries, not a misleading RAM-only
cache. No raw connection string or credential is in the filenames or metadata.

The immutable block carries original source-read timestamp and a checksum
bound to the project/source/typed-filter/parent/data-epoch/revision identity.
A block is atomically committed and synced **before** admission to RAM. A cold
process reads and verifies the disk block, reconstructs the native envelope
index and retains it in bounded RAM; RAM eviction never removes its disk file.
Disk quota is global; least-recently-used managed files evict independently.
A refresh writes and syncs a source generation tombstone **before** deleting
old files, so an old query cannot refill its former generation even after a
restart. Existing project query-cache clear also clears this source's parent
blocks. An explicit fresh render bypasses and invalidates raw blocks. Changed
static filters/source identity miss; paint/text edits keep the same raw source
identity. TTL uses the original source read, never the latest disk access.

The health response `postgis_query_cache.parent` includes RAM/disk counters,
quota, parent band and the most recent parent coverage report for **all**
enabled eligible vector layers (ready/pending/unsupported/fallback). The
report is one parent tile, not a territory-wide readiness claim. Each ready
row retains the verified original source timestamp and disk entry identity;
TTL expiry, source revision change, managed disk eviction or file metadata
change makes it pending. Hot RAM reads do not reload block bytes, but verify
that the managed disk entry still exists and touch its LRU. Paint-only saves
keep valid coverage, while changed filters or newly enabled layers are pending
until prepared. Older in-flight project snapshots cannot replace the newer
coverage plan. Active layers in the paint list load on demand; all other
eligible enabled sources (including visible but unpainted) can prefetch.
The parent render tries up to eight distinct deferred sources per request,
with a two-second per-source and eight-second total bound. A bounded
10-second retry cooldown for rejected/failed parent loads stores only failure
metadata; child queries still use exact SQL. A round-robin cursor and cooldown
let subsequent requests prepare other eligible sources even when early ones
are dense or unavailable. A ready raw block is not a guarantee that every
child intersection is locally provable; such a child uses exact SQL and the
coverage row identifies that reason.

Ordinary exact query result cache remains independently configurable. In
this persistent stage parent mode deliberately bypasses derived RAM and disk
PNG caches for mixed/PostGIS projects (no source age extension or previous
paint-revision artifact). Pure raster/local/drawing projects without PostGIS
keep their existing PNG caches. Managed drawing create/append retains only
independent raw PostGIS source cache; drawing scenes and project/PNG revision
remain freshly built. Default mode is unchanged. The parent hit propagates original source age via
the existing render lineage hook; enabling persisted final PNGs with parent
blocks requires testing all lineage paths, including standalone layers.

## Next stages (not implemented here)

- Exact native geometry intersection index, including crossing roads and
  polygons, with parity and native precision verification. Do not treat
  rounded WGS84 GeoJSON as native topology. Current ambiguous cases fall back.
- Whole-territory configurable bands (z1–6 overview, z7–10, z11–14 detailed
  shards), budgeted subdivision, cancellable prefetch, per-source coverage
  report. Low-resolution overview is not a full-resolution child source.
  Never fetch a whole planet's raw geometry at z1.
- Explicit full-region asynchronous preparation with progress and cancellation,
  automatic finer block subdivision after density limits, and UI controls.
