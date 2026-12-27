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
parent/query/disk cache policy. The complete PNG's expiry cannot extend
past the earliest valid source deadline. A source clear and revision
change revoke the old key even across process restart. Drafts, explicit
fresh renders and partial or unverifiable source results are not admitted
to this source-aware final cache. Active raster/MBTiles dependencies with
untracked source identity remain conservatively uncached; hidden raster
layers no longer disable caching for unrelated active vector data.

The example import publishes read-only full-snapshot regional schemas.
The validated example entrypoint sets the immutable generation marker
and active-pointer location. For exactly that regional catalog alias,
DSN, generation schema and one of the three known OSM tables, an exact
SQL-derived PNG can remain fresh for up to 300 seconds (also capped by
the final PNG cache TTL), even after its short-lived exact query bytes are
evicted. Actual cached parent blocks still use their original parent
deadline. External mutable PostGIS sources keep their ordinary query
deadline. An active-pointer mismatch disables final caching for the old
generation. Stop/restart the renderer when changing an imported generation;
manual external writes are not part of this immutable import contract.
Explicit source refresh invalidates the corresponding lineage.
