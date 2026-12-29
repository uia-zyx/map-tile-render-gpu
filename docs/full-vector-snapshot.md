# Immutable offline full-feature vector data archive

This explicit capture is **not the existing live PostGIS cache** and not a
quantized MBTiles pyramid. It scans every non-empty matching geometry from
the selected saved catalog PostGIS layers in one read-only REPEATABLE READ
transaction. It writes one full native EWKB geometry and its complete
renderer property object per feature, with WGS84 renderer geometry and a
conservative SQLite R-tree. It does not generate millions of empty world
tile slots. The archive is local SQLite, not PostgreSQL; ordinary XYZ
z0–22 views use indexed full geometry, not an upscaled raster or a clipped
z14 MVT. Existing geometry/feature/render budgets still apply: a very dense
overview can be rejected instead of silently omitting data. Fixed source
overview simplification is captured in the render geometry, while original
EWKB is retained. The renderer's existing 9-decimal GeoJSON contract applies.
Exact live appearance for all data/style combinations is not promised:
R-tree candidates are bbox-conservative, rather than a PostGIS exact
intersection, and source-order/overview optimizations can differ.

## Data workspace and API

Save a project first. Plan with
`POST /api/projects/{slug}/vector-snapshot/plan`, body
`{"revision":"<saved revision>","layer_ids":["roads"],"max_bytes":8589934592}`.
This operation estimates source rows/relation bytes from catalog statistics,
not exact filtered counts or archive size. It also checks free disk. No world
generation starts from plan. Then explicitly POST the same request to
`/api/projects/{slug}/vector-snapshot`. GET that endpoint returns progress
(actual features, input bytes and completed layers). POST
`/api/projects/{slug}/vector-snapshot/cancel` cancels between features/bounded
query waits. One background capture globally, six-hour default (operator setting MAP_VECTOR_SNAPSHOT_MAX_SECONDS, 60 seconds–7 days), one database,
1–128 selected layers. No partial config is published on failure, cancellation
or changed project revision. A crash may leave hidden staging files; they are
never activated and can be removed by the operator after stopping the server.
Resume of an interrupted database transaction is not supported; rebuild.
Completed capture status is durable. The original source/project is unchanged.

The storage directory defaults to `$MAP_PROJECTS_DIR/.vector-snapshots`,
or set an absolute `MAP_VECTOR_SNAPSHOTS_DIR` under a writable mounted store.
If absent the final directory is created under an existing parent. Private
operator deployment only. The default operator maximum is 8 GiB; configure
`MAP_VECTOR_SNAPSHOT_MAX_BYTES` explicitly (1 GiB–8 TiB), and request an archive
limit. A 5 GiB free-space reserve remains enforced. Estimates are advisory;
actual disk size is checked throughout. Do not start a planetary capture
without sizing storage and DB workload. The scope means **all available matching
source rows**; regional data is not a map of the entire Earth.

Supported: saved catalog bindings in one trusted local/private PostGIS database,
EPSG:4326/3857, XY geometry. Inherited typed SQL filters are frozen; unsupported
3D, transformed CRS, external assets/masks, drawings, raw SQL and raster sources
are rejected rather than silently lost. SQL data/source fields cannot be edited
in the sealed copy. Source attributes include all existing renderer properties;
graphical style filtering/paint/zoom selection remains editable.

## Use offline

A completed directory contains `map.rmsvector` and portable `config.json`.
Run an independent normal renderer with `MAP_CONFIG` pointing to that config
and a separate empty `MAP_PROJECTS_DIR`, without any PostGIS DSN/catalog.
The offline copy doesn't replace the original project automatically. No legacy
SQL fallback; changing SQL needs a fresh capture from the original project.
The configured vector source is read-only, pins its archive ID and capture revision (including on restart), and refuses project source filters;
a normal offline project may be created from these configured sources and
restyled. Current archive uses ordinary native XYZ rendering; vector MVT output,
expanded metatiles/WMS, local SDK decoding and public MBTiles export are separate
capabilities not claimed here. The background writer uses one Python 3 standard-library SQLite process; ordinary full-feature XYZ renders load system SQLite >=3.31 <4 directly in the Rust server, with bounded read-only pooled connections and no per-tile process or PostgreSQL. Linux package libsqlite3-0 is included in the Docker runtime; other-platform native archive runtime has not been validated. Legacy configured vector MBTiles remains on its existing helper path. No universal 20ms latency promise: geometry/style/PNG work and source density remain relevant.
