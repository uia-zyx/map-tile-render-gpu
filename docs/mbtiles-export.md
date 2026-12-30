# Portable MBTiles from the Tegola cache

In Data → MBTiles, use a saved project with an active Tegola generation (the
Studio prepares compatible saved projects automatically). Pick
the current map extent, enter WGS84 bounds, or explicitly choose the world.
Choose the physical zoom range and a maximum archive size, check the plan,
then create the archive. The job reports processed tiles; cancel at any time
before atomic publishing. Retrying a job reuses already published Tegola
source tiles. The archive is downloadable when complete.

The standard MBTiles 1.3 export is an **explicit portable copy**, not a second
live cache. It uses the same generation-validated source bytes as the vector
renderer, writes gzip PBF and indexed TMS rows, and stores the vector-layer
metadata and source/style/data revisions. Valid empty XYZ tiles are represented
by absence of a row. A failed, cancelled or stale job does not publish an
incomplete archive. Existing projects and canonical cache files remain intact.

Limitations:
- This is a quantized MVT copy, not the complete native geometry or full-style
  snapshot. Raster sources, PNG paint, labels, assets and masks are not exported.
  Native complete geometry groups are converted via the existing verified
  source reader and GEOS/geozero clip-and-quantize encoder, instead of exposing
  WKB packet placeholders. Dense/invalid geometry can exceed the existing
  native MVT budget; the export then fails closed. For measured-line and
  exact-point groups, only their ordinary quantized geometry and authorized
  scalar attributes are exported; private transport values are stripped.
  An operator can explicitly exclude the converted native-original groups
  and export the ordinary PBF subset; the plan lists excluded logical
  layers. If the saved project removed logical members from a retained standard
  parent, the exporter projects the verified tile to current group membership
  and authorized fields, discarding deleted rows/tokens and unused dictionaries
  without rebuilding warm cache data. Converted original-geometry groups with
  incomplete authorization still fail closed or require an explicit safe subset.
  No silent omissions. Use the full-vector snapshot for supported
  lossless full-geometry captures.
- The upper export zoom cannot exceed the actual generation's physical maximum.
  No additional source detail is invented by overzoom. The bounds are WGS84
  ([west,south,east,north]), without antimeridian wrapping. Whole-world requests
  still obey the checked tile-count, archive-size and disk budgets.
- One local job at a time; it materializes missing source tiles using the normal
  authorized Tegola path unless the generation itself is offline-only. No SQL
  fallback. Restarting a cancelled/failed export starts a fresh staging file
  while reusing compatible source cache entries.
- Mount a completed `map.mbtiles` as an ordinary vector MBTiles in a separate
  renderer's `MAP_EXTERNAL_MBTILES_DIR` (physical directory, server restart
  to discover sources). The archived source IDs are the physical MVT layer
  IDs; appearance is separately editable. This does not activate or replace the
  source in the originating project.

The private API is disabled in public viewer mode:

- GET/POST `/api/projects/{slug}/mbtiles/export`: status/start.
- POST `/api/projects/{slug}/mbtiles/export/plan`: validate and count.
- POST `/api/projects/{slug}/mbtiles/export/cancel`.
- GET `/api/projects/{slug}/mbtiles/export/{id}`: completed archive download.

Example request:
```json
{
  "revision":"<current saved revision>", "bounds":[35,51,36,52],
  "minzoom":0, "maxzoom":14, "max_bytes":2147483648,
  "allow_portable_subset":false
}
```

Files are published by default under
`$MAP_PROJECTS_DIR/.mbtiles-exports/{project}/{archive-id}/map.mbtiles`.
`MAP_MBTILES_EXPORT_DIR` may point to a dedicated absolute writable directory
without symlinks. The existing native MBTiles reader limits archives to 8 GiB.

In explicit direct SQL mode, existing completed archives are downloadable, but
new Tegola-based export requires switching back to the cached mode.

Optional server budgets: `MAP_MBTILES_EXPORT_MAX_TILES` (default 500,000, max
10,000,000), `MAP_MBTILES_EXPORT_RESERVE_BYTES` (default 5 GiB, minimum 64 MiB),
`MAP_MBTILES_EXPORT_MAX_SECONDS` (default 21,600 seconds, max seven days).
