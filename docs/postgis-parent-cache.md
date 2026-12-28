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
8 MiB compact indexed representation, 32 RAM entries per scope, and a bounded
RAM byte budget of 16 MiB up to 128 MiB depending on the shared source-cache
budget. The regional Compose defaults derive bounded RAM budgets from effective
container memory; exceeding RAM capacity never deletes durable disk blocks. The immutable encoded native envelopes
are indexed by xmin. Child selection is exact only where each eligible
geometry envelope is wholly inside the query rectangle or definitely
disjoint, or the native 2D topology proof below succeeds. Numerical ambiguity,
invalid/unsupported geometry and exceeded proof budgets use exact SQL.
A request whose query rectangle equals the original parent coverage needs
no further spatial predicate. No approximation or clipping of rounded
GeoJSON is used to infer child membership. Raw parent query failure or
density overflow never creates a usable cache entry. Mutable source TTL bounds data age; attested immutable managed blocks in
unlimited storage follow generation instead. An explicit fresh render invalidates the source generation and its parent blocks. Project snapshots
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
(root 512 MiB default, finite 16–16384 MiB or `unlimited` in the regional example) protect the store. Unlimited disk uses checked source/hash shards without a per-block startup RAM index, and the same free-space reserve as exact vectors; low/unknown space skips new admission. Public viewer mode disables it.
Unavailable or unsafe directory means online queries, not a misleading RAM-only
cache. No raw connection string or credential is in the filenames or metadata.

The immutable block carries original source-read timestamp and a checksum
bound to the project/source/typed-filter/parent/data-epoch/revision identity.
A block is atomically committed and synced **before** admission to RAM. A cold
process reads and verifies the disk block, reconstructs the native envelope
index and retains it in bounded RAM; RAM eviction never removes its disk file.
Finite disk quota uses least-recently-used managed files; unlimited mode does not evict based on a fixed byte/entry quota.
A refresh writes and syncs a source generation tombstone **before** deleting
old files, so an old query cannot refill its former generation even after a
restart. Existing project query-cache clear also clears this source's parent
blocks. An explicit fresh render bypasses and invalidates raw blocks. Changed
static filters/source identity miss; paint/text edits keep the same raw source
identity. Mutable TTL uses the original source read, never the latest disk access. The launcher-attested imported generation is immutable: its complete managed parent remains valid until generation/source/filter changes or explicit invalidation, even after cold restart and short RAM expiry.

The health response `postgis_query_cache.parent` includes RAM/disk counters,
quota, parent band and the most recent parent coverage report for **all**
enabled eligible vector layers (ready/pending/unsupported/fallback). The
report is one parent tile, not a territory-wide readiness claim. In background mode older queued regions may fill on disk without replacing the latest interactive band in the report. Each ready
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

Ordinary exact query-result disk cache is independent of parent-cache policy.
Managed exact blocks can remain durable with parent probes `off`. Complete
saved PNGs use persistent source/filter and parent/exact generation revisions;
external mutable PostGIS keeps the earliest actual source deadline, whereas
attested immutable imported generations can retain completed PNGs for their
configured separate TTL (regional default 24h). Project/style/drawing changes
rotate the saved PNG scope. Draft/partial/error results are not persistent
PNG hits. See [complete PNG cache](COMPOSITE_CACHE.md).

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

Example hierarchy starts `1,4,8,12,14,18`, inclusive non-overlapping bands
1–3, 4–7, 8–11, 12–13, 14–17, 18–22. Only layers whose current saved visibility and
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
path. Background policy and managed-generation eager policy try complete existing regions before a new parent probe. External eager preparation keeps explicit per-band behavior. Managed older-band adaptive depths and compatible wider halos remain reusable.

At most 64 deterministic nearby/ancestor keys are considered, and at most
two existing blocks read. A source with no indexed on-disk files skips this
search entirely. Finite-quota negative lookups can use the in-memory index; unlimited storage checks only the bounded deterministic shard paths without scanning the corpus. Positive results
still undergo source timestamp, revision, checksum and file validations.
No decoded scene or raw block quota is expanded, and mutable source TTL and
fresh invalidation remain unchanged.

Health adds `region_reuse_candidates`, `region_reuse_hits`,
`ancestor_reuse_hits` and per-disk `index_misses`. A ready cache miss is not
proof that the database or disk cache failed: the next exact native query
remains authoritative. Large dense regions that cannot fit a complete bounded
block still take the existing exact child path.


## Background-mode visible pyramid warming

With `MAP_POSTGIS_PARENT_INTERACTIVE_POLICY=background`, foreground rendering
uses ready raw blocks or exact child SQL; it never waits for a new parent
probe. Successful viewport tiles, including final-PNG hits, now enqueue a
bounded recent demand keyed by the project snapshot and its parent z/x/y
region. Multiple viewport tiles for the same parent coalesce. A single
process-wide worker holds at most eight pending regions, one native source
query at a time, and waits for 100 ms of continuous foreground idle before
attempting a fill. Each recent region is drained across its distinct
full source/filter/revision block identities (maximum 64 attempts and 45 s
since last demand). The queue holds only weak project references. An older
snapshot cannot replace the saved project's current coverage plan.

Every source query keeps the existing 1.5 s background deadline and bounded
shared source permit. New foreground work interrupts it within the 25 ms
poll interval; interruption is not a permanent source error or complete
block. A successful complete block is atomically committed to the existing
parent disk index before RAM admission. Per-block single-flight still
prevents duplicate native fetches; density/byte/proof failures retain exact
SQL fallback. No new DB tables, indexes, MBTiles migration or reimport.
The parent key already binds z/x/y, native coverage halo, source/filter,
data generation and geometry tolerance: a ready z14 block can serve z15–20
where exact membership is proven. Latent higher-zoom layers **within the
configured band** are included. Lower-band or density-split coverage does
not imply all descendants are ready.

Health adds `background_enqueued`, `background_coalesced`, `background_evicted`,
`background_preempted`, `background_drained` and queue/attempt/age limits.
Debug `parent_background_attempt` records parent z/x/y, safe layer id,
elapsed and outcome (ready/rejected/timeout/preempted). A burst should drain
multiple eligible layers once quiet, not one attempted layer then silently
forget the rest. The bounded queue is demand-driven, not a whole-world bulk
pre-render; request new regions to prepare them. Disk TTL/quota and source
revision checks still apply independently.


## Durable adaptive subdivisions of dense managed parents

The regional, launcher-attested **immutable** generation can use a tiny
checksummed density ledger alongside its existing durable parent blocks.
A completed native parent query rejected by the fixed feature/byte budget
(8,000 / 6 MiB) writes a distinct versioned marker bound to the exact source,
filter, generation/revision, parent z/x/y and halo identity. Unknown geometry,
connection failures, timeouts, interrupted work or absent disk space do not
become permanent density markers. On restart a valid marker skips only the
known oversized speculative query; an exact foreground child is never
suppressed. Explicit source refresh atomically rotates the source revision
and removes owned markers and shards. Mutable/external sources retain their
existing finite TTL and process-local cooldown behavior.

For managed parents (including a single z14 band), a visible child derives
up to eight deterministic finer candidates down its own ancestor path,
starting at z+2 where available. Each candidate uses the smallest discrete
halo (256/512/1024/1200px, or an applicable smaller overview halo) whose
native rectangle encloses the actual requested BBOX. Up to 32 deterministic
ready-only compatible halo keys may be checked; at most two complete stored
files are read. A foreground request still attempts at most one new finer
query, after any coarse attempt. Further visible/idle demand can advance
past persisted rejected candidates instead of repeatedly executing them.
No global child enumeration, no extra tables, indexes or whole-world SQL.

A successful raw shard is the coverage evidence: it is checksummed, complete
for its own native rectangle and atomically persisted before RAM admission.
A descendant is rendered from a **single** proof-complete covering shard,
including a compatible larger previously stored halo; insufficient coverage
or ambiguous native geometry falls back to exact online child SQL. The
system does not union overlapping shards, deduplicate feature bytes, mark a
partially prepared coarse block "complete", or promise zero SQL for genuinely
over-budget exact child queries. `density_ledger_hits`, `density_ledger_writes`,
`managed_shard_candidates` and bounded query/search limits are available in
health. The disposable native fixture exercises progressively finer actual
PostGIS density rejections, two viewed child regions under the same coarse
z14, 48-hour source timestamps, restart reuse with zero SQL, source refresh
and byte-identical complete PNGs against direct SQL.

## Dense geometry and CUDA raster work

Ordinary unmasked polygon layers on the CPU and CUDA server paths now keep
the existing per-feature tessellation limit and emit feature meshes in their
original order into a bounded complete tile (up to 8 million vertices).
Complex symbol, mask, hatch, dash, casing, aggregation and WGPU paths retain
their existing limits. No geometry, feature attributes, fill or outline is
silently discarded. A single over-limit feature or a tile exceeding the
complete bound still returns a typed error.

The CUDA path keeps the established 125,000-reference ceiling for one
launch. If the normal spatial-bin planner cannot fit the tile, bounded
contiguous triangle chunks preserve complete floating-point four-sample MSAA
and blend state in a fixed 4 MiB device buffer until the final resolve.
The cap is 64 kernel launches per tile; genuinely pathological workloads
still return a typed error. No transparent layer omission, CPU fallback,
intermediate resolved RGBA blending, or reordered triangles is used.

### Detailed managed descendant idle coverage

An interactive visit in a detailed managed parent band (z14 and above) queues
the raw signatures of visible-enabled layers that become eligible in **any
later configured zoom**, not just the current band's paint list. The raw
signature still includes source, inherited SQL predicate, generation and
revision, so different paint layers can share it only if the underlying query
is identical. This is limited to attested immutable regional data with the
durable disk contract, and never starts extra speculative SQL in foreground.

When a detailed parent is rejected for density, the idle worker may try its
four XYZ children with their independent renderer halos, then refine only
children whose own admission fails. It prioritizes the currently viewed
quadrant, keeps the existing eight-demand/64-attempt/45-second bounds and
foreground preemption, and does not union overlapping feature sets. A complete
earlier raw shard that covers the entire newer band can avoid a redundant
background query. Every actual request still runs the native membership proof;
an unproven/missing shard uses exact PostGIS. A coarse row remains fallback
in health when only its descendants have been covered; do not interpret this
as globally complete coverage. Cache refresh, disk free-space reserve and
generation fences remain authoritative.

If an immediate detailed child is itself rejected for density, the idle
worker may also prepare that **exact saved-composite raw query** (up to 16
separate attempts during the same 45-second demand, alongside the 64
parent attempts). It uses the identical renderer BBOX, tighter polygon
candidate, inherited predicate, feature zoom and attribute key; masks,
drawings, mutable sources and unavailable exact storage are excluded.
The existing complete exact disk admission and generation fences decide
whether it is reusable. Health reports exact warm starts/completions/
finishes separately; a completion requires physical disk readback and
does not mark the rejected parent or any sibling complete. New visible
work preempts both lanes, with no extra foreground queries.

When the full detailed parent and an immediate child both reject for
density, the idle planner tries a **compact native halo on the same
ancestor core** before expanding all deeper children: 384px can cover
all z+2 descendant cores and their complete 1200px halos; 256px can cover
z+3 and finer. A smaller halo is a separate raw key, never a truncated
1200px block. Its exact BBOX is checked against every child; no uncovered
child is skipped and native GEOS/geometry membership remains mandatory
on every foreground read. If both compact volumes reject, the original
bounded subdivision continues. Exact raw z+1 fallback remains independent.
This avoids repeating overlapping wide queries when one proven compact
ancestor is enough. Coarse coverage still remains fallback.
