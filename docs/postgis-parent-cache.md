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
disjoint, or the native 2D topology proof below succeeds. Numerical ambiguity,
invalid/unsupported geometry and exceeded proof budgets use exact SQL.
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

## Native line/polygon crossing proof (v2 parent payload)

The raw parent SQL carries original 2D native EWKB (base64 on the wire, binary
in the block), native envelope, PostGIS validity flag and GEOS version. The
renderer still uses the **same complete original renderer GeoJSON** selected
by child SQL; it never clips/simplifies native geometry for the output. Points
use the existing envelope proof; valid XY lines/polygons/multi-geometries may
use the [GEOS C API](https://libgeos.org/usage/c_api/) on original EWKB. A fixed
system `libgeos_c` library must provide supported GEOS 3.11–3.14 and reentrant
rectangle/predicate APIs; server GEOS must report supported 3.11–3.15 (including current
PostGIS 16-3.7 GEOS 3.15.1). The local C API range remains independent. Unknown versions, missing symbols, invalid or non-XY/curved/collection
geometries never receive a positive local proof. Each candidate is checked
again for native SRID, type, dimension and validity.

The exact native search rectangle lies between a conservative inner and outer
rectangle (1 mm EPSG:3857 or 1e-9 degrees EPSG:4326). Native geometry intersecting
inner is included; geometry disjoint from outer is excluded. Boundary-only
intersection, any predicate error or uncertain case falls back to original
indexed PostGIS query for the entire child. Up to 256 topology proofs / 2 MiB
EWKB per child and 512 KiB per feature; above bounds fall back. Existing
8,000-feature / 6 MiB parent response / 8 MiB compact block limits include
EWKB now; larger parents may fall back earlier, never silently truncate.
Health counters `native_geometry_proofs` and `local_geos_version` distinguish
actual geometry proof from simple envelope-based cache hits.

Managed disk marker/checksum/quota/generation/TTL are unchanged. The v2 block
key includes the new format, so v1 blocks cannot be mistaken for native EWKB;
old managed files expire/evict normally and the first v2 request refills the
block. No database reimport or new database index. Actual supported GEOS pair
is reported by the native fixture; other supported-version combinations use
the conservative predicate with SQL fallback, not an unrestricted promise of
all geometries or all DB/GEOS versions.

## Next stages (not implemented here)
- Whole-territory configurable bands (z1–6 overview, z7–10 intermediate,
  z11–14 detailed shards with descendants to z20), budgeted adaptive subdivision
  into finer complete raw shards and cancellable prefetch with per-source
  coverage report. An overview/simplified layer has a separate exact query key
  and is never treated as full-resolution source coverage for finer children.
  Never fetch a whole planet's raw geometry at z1.
- Explicit full-region asynchronous preparation with progress and cancellation,
  automatic finer block subdivision after density limits, and UI controls.

## Bounded multiband hierarchy (optional)

The same variable accepts strictly increasing starts, for example
`MAP_POSTGIS_PARENT_ZOOM=1,4,8,12,14` with
`MAP_POSTGIS_PARENT_MAX_ZOOM=20`. Its bands are 1–3, 4–7, 8–11, 12–13,
14–20. A single number retains the original detailed-band contract and names.
Low bands use 32/128/256 px parent halos rather than an unbounded shared
halo; detail retains 1200 px. A complete block must cover the exact request
rectangle (including all style/label/search padding). A composite request with
a large shared halo may not fit a coarse block; its exact online query is
retained rather than performing an unnecessarily broad parent fetch.

Each coarse preparation gets a two-second total deadline. A density/budget
rejection may attempt one deterministic smaller ancestor along the requested
path; this also has bounded coverage and must be complete before reuse.
Neither an incomplete deposit nor geometry generalized for a different
tolerance may serve any child. Native membership remains exact. A configured
catalog overview whose maximum zoom is below 14 can cache the SQL renderer's
exact simplification result with its original native membership geometry;
the exact tolerance and region halo are in the disk identity. Detailed raw
blocks never share this identity. The source refresh, epoch, TTL, and bounded
disk/RAM quotas continue to apply across all bands. At each band start the
composite still prepares enabled later-visible sources; its UI draws only
the currently eligible layers. This is demand-driven and does not guarantee
cache completeness for a whole country or planet.

Health adds `bands`, `adaptive_loads`, `adaptive_hits`,
`uncovered_fallbacks`, and `probe_timeouts` under
`postgis_query_cache.parent`. Distinguish wide-request fallbacks and incomplete
dense regions from verified child reuse. No new indexes or database import.

## Interactive priority (examples/default Compose)

`MAP_POSTGIS_PARENT_INTERACTIVE_POLICY=background` makes cold parent misses
fall back immediately to the exact visible-source query. Existing complete
blocks still use the same local native geometry membership proof. The parent
cache is filled opportunistically after a successful complete composite: one
process-wide idle worker, no HTTP queue slot, one bounded 1.5-second native
read per wake, no waiting for a renderer permit. If foreground is busy,
background work is skipped; a new foreground job can preempt an in-flight optional read. `eager` keeps the historical synchronous policy
for controlled preparation/testing. Dense rejected blocks have 120-second
cooldown (source revision fences it), and a later idle descendant may attempt
a smaller complete block. No partial parent block is considered valid.

Example hierarchy starts `1,4,8,12,16`, inclusive non-overlapping bands
1–3, 4–7, 8–11, 12–15, 16–20. Only layers whose current saved visibility and
zoom/scale range intersect **that band** are planned; latent layers in the
same band are allowed, z16-only layers cannot enter z4. No full-world preload;
low bands may have no complete raw blocks. Direct exact leaf reads and style
filters are always independent of speculative density/byte caps.

A union that actually exceeds its 8,000-feature/6 MiB budget is bypassed for
120 seconds for the same authorized source/filter/BBOX identity and briefly
(10s) for the same predicate family and comparable extent. This is only an
optimization hint; direct leaf reads remain complete and expensive unions do
not repeat on every preview. Logs distinguish `parent_probe`, `group_batch`,
`direct_tile`; count-first speculative rejection does not serialize geometry,
so `bytes_measured=false` on those logs.

`MAP_POSTGIS_TIGHT_POLYGON_BOUNDS=1` keeps the existing conservative 256/512/1024 px geometry-only polygon path for detailed tiles.

The shared overlay renderer needs a generous 1,200-pixel neighborhood for labels and point symbols. An explicitly simplified (`postgis_simplify_m`), generalized overview at z≤12 with no active label, spatial mask, symbol passes or aggregation may instead use a bounded geometry-only neighborhood (64/128/256/512/1024 px, according to paint footprint). The query still requires the previous exact broad native intersection: the tighter native BBOX is an additional indexed candidate condition, not geometry clipping, arbitrary row truncation, or a new spatial index. Verified EPSG:3857 polygon/multipolygon and line/multiline typmods qualify; unknown or mixed geometry and other projections keep the old bounds. World-edge features conservatively remain eligible. The existing `MAP_POSTGIS_TIGHT_POLYGON_BOUNDS=0` disables this narrowing for diagnosis (the historical option name is retained for compatibility).

The existing opt-in screen-space minimum polygon bounding area and line bounding diagonal rules can be checked against the native source envelope before simplification/transfer (5% margin); the renderer still applies the full rule. Label-active layers keep their full collision halo, independent of eligible extent culling. Source cache identity includes the effective extent thresholds and query bounds. No new import, table, column or index is required, and exact detail/inspection queries and the ordinary count/byte ceilings are unchanged. Very dense actual visible geometry can still exceed explicit budgets and yields a typed layer error rather than a silently incomplete tile.

### Ready-region reuse and negative disk lookups

The background interactive policy first uses a matching exact RAM result or
complete exact disk result. If no exact entry exists, normal parent/split keys
are checked. A complete existing raw region around a nearby parent, a prior
density subdivision, or an earlier configured zoom band can also serve the
child when the exact query BBOX is wholly contained. This never initiates
another parent SQL query. Speculative directional prefetch also uses the
same ready-only path, without eager parent probes or nested fills. The same canonical source/filter/epoch/revision and
native geometry membership checks apply; simplified overview data never
crosses bands. Style-dependent overview area filters retain their exact SQL
path. The historical eager policy retains its explicit band-fill behavior.

At most 24 deterministic nearby/ancestor keys are considered, and at most
two existing blocks read. A source with no indexed on-disk files skips this
search entirely. Negative parent/exact disk lookups return from the in-memory
index without acquiring a disk worker or opening a file. Positive results
still undergo source timestamp, revision, checksum and file validations.
No decoded scene or raw block quota is expanded, and mutable source TTL and
fresh invalidation remain unchanged.

Health adds `region_reuse_candidates`, `region_reuse_hits`,
`ancestor_reuse_hits` and per-disk `index_misses`. A ready cache miss is not
proof that the database or disk cache failed: the next exact native query
remains authoritative. Large dense regions that cannot fit a complete bounded
block still take the existing exact child path.
