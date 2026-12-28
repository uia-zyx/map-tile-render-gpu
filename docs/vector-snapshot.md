# Optional immutable vector snapshots — first native backend

This opt-in path is **not the existing live PostGIS cache**. An operator can
make a bounded, independent offline MBTiles snapshot from selected saved
catalog PostGIS layers. It never writes to the original database or project.
The server must have project revisions enabled and an existing real directory
configured as MAP_VECTOR_SNAPSHOTS_DIR (absolute path, writable by the
renderer, e.g. /store/snapshots in a deliberately mounted store).

## API and launch

POST /api/projects/{slug}/vector-snapshot/plan and POST
/api/projects/{slug}/vector-snapshot accept the same body:

    {"revision":"<current project revision>", "bounds":[37.59,55.69,37.61,55.71],
     "min_zoom":10,"max_zoom":14,"layer_ids":["roads","buildings"]}

Bounds are west/south/east/north in WGS84, non-wrapping and inside the Web
Mercator world. The plan returns exact tile ranges/count, selected layer count
and a conservative compressed-byte ceiling (not a measured data estimate).
Select a manageable AOI. Recommended first profiles are contiguous regional
0–14 or a narrower range, then 15–16/18 for selected detail AOIs. Sparse levels
1/6/8/10/14 are **not** silently fabricated into exact coverage, and z14 overzoom
does not invent z15–22 detail. The current reader rejects ungenerated zooms; the ordinary layer visibility gate may hide an off-zoom layer before the reader is invoked. Coverage is exposed in the layer metadata so UI can distinguish unavailable data from an intentionally hidden layer.

Start returns a job ID. GET /api/projects/{slug}/vector-snapshot returns
running/complete/failed/cancelled, completed and total tile counts. POST
/api/projects/{slug}/vector-snapshot/cancel requests cancellation between
bounded queries; a query has a 30-second timeout. One generation globally,
one-hour max, 100,000 native tiles, 64 selected layers, 8 GiB archive, 5 GiB
free-space reserve. On complete the job returns relative config path
snapshot-ID/config.json under the configured directory. The private staging
directory is never activated; incomplete or revision-changed jobs do not
publish a completed config. No raw SQL or credentials in API replies.

The output directory contains map.mbtiles and config.json. Launch a second
ordinary renderer with MAP_CONFIG=<absolute snapshot directory>/config.json
and a separate MAP_PROJECTS_DIR, or point an offline deployment's renderer
at that config. It contains no PostgreSQL catalog, relation, DSN or live
fallback. Clone the configured layers into an ordinary project and edit
graphic styles as usual; source filter modifications are rejected. Return
to the original live deployment or generate a new snapshot when changing
SQL. This first backend does **not** auto-replace an active live project,
provide an in-UI job control, or add SDK convenience methods; API consumers
can use the endpoint directly. Original data/other projects remain intact.

## Guarantees and precision

The native service resolves the saved project's existing catalog binding
and inherited typed filters. Selected layers must use the same configured
PostGIS connection; all database reads use one read-only REPEATABLE READ
transaction. Raster, hybrid drawing, noncatalog/raw SQL, linked masks and
external pattern/point images are deliberately rejected. The layer's
effective source zoom coverage is bounded; all matching source geometries
within that coverage are read, not only the currently visible graphic filter.
All supported scalar catalog fields and a snapshot-stable tuple identity
are stored. Complex attributes are reported in vector layer metadata;
a saved style explicitly requiring an unsupported field fails. The ID is
stable across clipped fragments *within this capture*, not across rebuilds
or VACUUM. Existing user ID/osm_id attributes are retained when scalar.

PostGIS ST_AsMVTGeom produces quantized clipped geometry (4096 units with
1024 unit/64px buffer). Each tile's candidate, valid geometry and decoded
feature counts must match. Any feature collapsed/dropped by quantization,
unsupported geometry/value, excessive feature/vertex/byte count, SQLite
integrity, disk reserve or cancellation fails closed. It never publishes
a partial/silently reduced dense tile. Ordinary empty in-coverage tiles have
explicit compressed empty rows; a missing row or outside coverage is not an
empty tile. Metadata includes vector_layers and a completed coverage manifest,
with TMS row addressing. The reader uses immutable indexed SQLite and native
MVT geometry. Pixel-identical source geometry is not promised (quantization,
clipping and field type conversion apply). Labels, dashes and cross-tile
polygons can still differ from the live full-geometry renderer; stable IDs
and 64px padding are prerequisites for future bounded fragment joining and
metatile rendering, not evidence that these are finished. No arbitrary-CRS
WMS, sparse parent reuse or overzoom claim.

The existing live lossless PostGIS region/PNG cache remains unchanged. It
preserves full raw geometries, source/filter and generation fences, TTL for
mutable relations, exact child fallback, singleflight and disk reserve.
A future shared block identity should use source/filter/generation, geometry
identity, bounds, precision and buffer contract; mutable live entries must
never alias a sealed immutable snapshot or be satisfied from a clipped
parent that cannot prove child completeness. Extend native fragment joins
only after adjacent XYZ vs metatile/label pixel tests and measured source
query counts, not by replacing the lossless live cache with lossy MVT.

Primary specifications: [MBTiles 1.3](https://github.com/mapbox/mbtiles-spec/blob/master/1.3/spec.md),
[ST_AsMVT](https://postgis.net/docs/ST_AsMVT.html),
[ST_AsMVTGeom](https://postgis.net/docs/ST_AsMVTGeom.html).
