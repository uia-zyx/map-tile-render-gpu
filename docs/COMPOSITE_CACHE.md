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

## Saved PNG cache with a verified Tegola generation

Saved composites use a restart-stable PNG key for the active immutable Tegola map, source/field/filter identity, style revision and selected visible/mask dependencies. The active generation is rechecked before accepting a final cache hit and before publishing a completed image. A missing, replaced, unverified or unsupported managed generation fails closed; no old generated vector cache or child SQL fallback is used. A direct unversioned external PostGIS source remains an explicit uncached input and does not acquire a persistent composite PNG identity.

Draft paint overrides, partial results and explicit frozen-source refresh are not cacheable; rejecting a frozen refresh must not evict an otherwise valid immutable final PNG. External vector/raster MBTiles and supported local GeoTIFF/COG retain their independent file revision checks. Raster-source caching and final PNG caching are separate from the single generated vector cache. See [Tegola native cache](TEGOLA_NATIVE_CACHE.md).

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
