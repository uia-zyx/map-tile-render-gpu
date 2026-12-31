# Experimental measured 3D terrain

This is an isolated server-rendered XYZ PNG experiment, not a change to the
ordinary 2D renderer. With `dem=auto` (default), exactly one project-owned
validated metre DEM is preferred; otherwise one operator-registered validated
DEM is used. If there are multiple candidate DEMs in the selected scope, no
source is guessed. Use `dem=project:images/dem/<validated-asset>.tif`,
`dem=registry:<id>`, or `dem=off` to explicitly choose flat rendering. Source
names are identifiers, not arbitrary local paths or URLs.

The same geographic XYZ footprint is sampled on a globally aligned
EPSG:3857 lattice using bilinear GDAL warp, bounded at 160×160 mesh vertices.
Lattice LOD is derived from zoom and a fixed source-global displacement buffer;
independent tiles sample matching shared nodes and facet diagonals.
Valid physical heights in metres are converted to Mercator vertical lengths
by local latitude scale. A source-wide constant origin is chosen from the
measured elevation range (bounded small rasters), or the conservative
terrestrial range (large rasters with safe tiled overviews). This is an
orthographic render origin, not a change to the DEM's vertical datum.
No viewport-local normalization or fake relief is used.

Roads and surface polygons are clipped and draped across valid terrain
facets. Building foundations have measured elevations at each base vertex,
with horizontal roofs; missing foundation samples suppress the corresponding
building. Point models are rigidly grounded. NoData facets are not rendered;
outside DEM coverage the PNG can be transparent. With no selected DEM, the
independent old flat 3D reference is retained. The renderer does not invent
missing elevations, nor render the former planar cast-shadow proxy on relief.
A complete physical cast-shadow map is future work.

Source fingerprints (path/id, file metadata and on Unix device/inode/ctime)
are part of the 3D PNG cache key and checked before storing output. Project
assets additionally retain content-addressed SHA validation. A changed
source triggers fresh profiling/sampling; ordinary 2D cache is separate.
High zoom/tilt and very large physical elevation ranges may exceed the
bounded source buffer and return a clear 422 rather than paint misleading
partial geometry. Large rasters require bounded internal tiled overviews;
there is no new database import or deletion.

Native regression runner (requires Pillow and an already prepared geographic
fixture including config.json and dem-registry.json):
```
python tests/oblique_terrain_http_smoke.py target/debug/map-tile-render-gpu /path/to/fixture /tmp/terrain-proof 7.4293 43.738 16
```
The script compares flat and true DEM rendering, cold/warm bytes, sibling
cache hits, transparent out-of-coverage, and cache invalidation after changing
the copied DEM's revision metadata. It never modifies the original fixture.
