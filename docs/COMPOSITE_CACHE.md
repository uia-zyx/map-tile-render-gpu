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
