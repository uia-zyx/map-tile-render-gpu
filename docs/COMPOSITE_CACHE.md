# Saved composite XYZ and ZIP cache

Grouped saved XYZ export already exists at `POST /exports/xyz` or
`POST /api/projects/{slug}/exports/xyz`. It accepts a zoom and bounded tile
range, configured layer IDs and optional shared collision priorities and buffer.
When using shared composition, the request must not contain layer overrides.

The shared ZIP now uses the same final PNG cache as the matching saved
composite XYZ GET/POST request. Matching means the same active project
snapshot, XYZ coordinate, renderer, exact ordered layer IDs, priorities and
buffer. Each cached member is byte-identical to the corresponding tile.
A cold export can warm these tiles for browsing, and an export can reuse
existing warm tiles. There is no separate unbounded background workload.

The existing project cache is still capped at 128 entries and 16 MiB
(64 MiB total across project scopes), with a 30-second insertion-based
freshness lifetime and LRU eviction. The root cache retains its existing own
limits. An export can exceed the cache capacity or outlast the freshness
lifetime: not every tile will necessarily still be warm when browsing the
region later. Project activation/restart creates a distinct snapshot;
draft previews and WMS (which can use a different scale) do not share
these final composite bytes.

The shared ZIP `manifest.json` includes additive
`composite_cache: {"hits": N, "rendered": M}` counters for successfully
archived PNG members. They can demonstrate reuse without relying on network
or machine-dependent elapsed times. Independent-layer ZIP behavior, admission,
work/size limits, cancellation and partial archive reporting remain unchanged.

## Saved PNG cache with parent PostGIS source cache

A saved Studio POST with no style/opacity/blending overrides uses the same
bounded complete-PNG cache as saved GET, including maps with more than
32 configured layers. Its cache key follows the selected visible source
and mask dependencies, the exact source identities and persistent parent
revisions, project/style/drawing revision, source epoch, and effective
parent/query/disk cache policy. Process-local generation is an in-flight fence,
not part of the restart-stable key; persisted source revisions handle invalidation. For mutable dependencies, the complete PNG's expiry cannot extend
past the earliest valid source deadline. For a fully attested immutable generation or checked local TIFF revision, the finished image has its own disk TTL. A source clear and revision
change revoke the old key even across process restart. Drafts, explicit
fresh renders and partial or unverifiable source results are not admitted
to this source-aware final cache. Active raster/MBTiles dependencies with
untracked source identity remain conservatively uncached; supported, standalone local GeoTIFF/COG with the existing raw raster cache enabled is fenced by its exact canonical file revision (inode/device, length, mtime and ctime). Hidden raster
layers no longer disable caching for unrelated active vector data.

The example import publishes read-only full-snapshot regional schemas.
The validated example entrypoint sets the immutable generation marker
and active-pointer location. For exactly that regional catalog alias,
DSN, generation schema and one of the three known OSM tables, an exact
SQL-derived PNG can remain fresh for the configured final PNG cache TTL
(regional default 86400 seconds), even after short-lived exact query bytes or
parent blocks are evicted. The parent revision and active generation are
checked at lookup and admission. No mutable source gets this extension. External mutable PostGIS sources keep their ordinary query
deadline. An active-pointer mismatch disables final caching for the old
generation. Stop/restart the renderer when changing an imported generation;
manual external writes are not part of this immutable import contract.
Explicit source refresh invalidates the corresponding lineage.

## Exact PostGIS vector disk tier

Regional examples enable `MAP_POSTGIS_EXACT_DISK=1` for launcher-attested immutable managed generation tables. It contains complete ordinary exact query GeoJSON (not rendered PNGs or generalized parents), independent directory and quota from parent blocks. Default `MAP_POSTGIS_EXACT_DISK_MAX_MIB=unlimited` removes the byte quota but requires actual POSIX filesystem space above `MAP_POSTGIS_EXACT_DISK_RESERVE_MIB=5120` plus the new entry. Low/unknown free space skips admission; never deletes user DB/project data. Maximum complete entry 32 MiB. Default unlimited mode uses direct sharded files and bounded recent verification metadata rather than a fixed entry-index limit; finite 16–16384 MiB quotas remain supported. Default managed exact TTL is `unlimited` (finite 1–86400s opt-in); generation/pointer/revision changes or explicit source refresh invalidate data. Unattested external mutable sources retain short RAM TTL and online reads. Parent cache may be off: the exact tier has its own persistent revision and source-clear fence; saved PNG identity includes both active persistent revisions. Complete source payloads may be recolored without SQL even when raw RAM quota cannot admit them; draft PNG and partial composites still never enter final PNG cache. Exact disk I/O is bounded, checksum/age/revision/active pointer checked. Corrupt/missing/expired entries fall back online. In DEBUG logs `composite_cache_lookup`/ `composite_cache_admission` report validated XYZ, a process-local salted key, reason, cache tier and TTL; `postgis_raw_cache_admission` includes quota use. Same tile/key in a continuous process can be compared without logging DSNs, SQL, properties or filesystem paths.


## Persistent complete PNG capacity and duplicate requests

Regional Compose defaults to `MAP_DISK_TILE_CACHE_MAX_MIB=unlimited`,
`MAP_DISK_TILE_CACHE_RESERVE_MIB=5120` and
`MAP_DISK_TILE_CACHE_TTL_SECS=86400` (maximum configured TTL 24h).
Explicit finite 16–16384 MiB quotas preserve the previous bounded eviction
mode. Unlimited mode stores checksummed files directly with no fixed tile
entry limit or per-entry RAM index. The current disk/namespace totals are
reporting counters (expired files are removed on lookup or restart); on an
exceptionally large number of distinct scopes the bounded scope counter can
show unknown instead of guessing. The global count and bytes are still
reported. Free space is verified before writes; low or unavailable free space
skips admission rather than deleting user data. The reserve protects the
filesystem used by the PNG directory; other processes must manage their own
writes too. Existing managed expiry and explicit scoped clear remain intact.

A saved tile's exact key joins a bounded render/write flight. Duplicate
foreground requests wait for that PNG instead of starting parallel source
queries; speculative requests never wait for an existing flight. Four
blocking disk-I/O workers can read/checksum distinct files concurrently.
Writes remain serialized around disk reserve, ownership and atomic
admission. Partial PNGs, transient failures, draft styles and explicit
fresh reads do not become false persistent hits.

Native test: `python3 tests/durable_png_cache_http_smoke.py path/to/map-tile-render-gpu`.
It exercises four concurrent identical requests, pan/zoom return, short raw
cache expiry, saved GET/POST identity, no-op save, renderer restart, actual
GeoTIFF replacement/removal and paint revision. The managed PostgreSQL fixture additionally checks concurrent over-RAM exact bytes, neighbor/parent/return, protected exact-only PNG source refresh/restart, mutable legacy TTL, and a complete z14 parent serving z16–20 after an aged 48-hour source timestamp and cold restart with zero SQL. PNG lifetime remains explicitly capped at 24h; the complete managed vector block itself is generation-bound.
