# Exact native point coordinates in one Tegola cache (preview)

This profile is explicit and off by default. It applies only to the
immutable managed regional `planet_osm_point.way` 2D EPSG:3857 Point
source and the supported native point style subset. It does not apply to
external catalog sources, MultiPoint, source simplification, spatial masks,
project image assets, or other geometry types.

The saved project compiler freezes an additional scalar in the **same**
standard Tegola MVT physical source group. PostGIS performs the ordinary
indexed source selection, typed predicates and MVT clipping, and derives
the original WGS84 binary doubles using a single transformation and
big-endian 2D Point WKB. The standard scalar `rmspt1:<32 lowercase hex
characters>` carries those original coordinates. The native cache
consumer verifies the coordinate encoding and checks that the original
Point is within half the encoded grid cell and the actual source buffer.
It reconstructs the native exact Point and removes this transport-only
attribute before property/style evaluation. The MVT dictionary, geometry,
feature, compressed and decoded budgets remain bounded.

A point-only native composite needs one same-generation source ancestor
covering the complete point/text collision neighborhood. It uses the
exact restored points for both markers and labels; it does not fetch a
second fine geometry tile. Paint changes can rebind the same immutable
source generation when the selected fields and source definitions remain
valid. Warm reads never require source SQL.

For low zooms, the compiler may use the existing committed importer
provenance: the exact generation-local `source.json` and `manifest.json`
must agree on the verified staged snapshot's actual node extent and
digest, match the active generation and expected managed Point table,
and lie within valid Web Mercator bounds. The user-selected render bbox
does not establish this proof. If provenance is absent or invalid, a
viewport with insufficient encoded halo remains explicitly unsupported.
No external source is silently clamped to this domain. The domain
intersection can prove a point search empty without reading cache tiles.

The browser continues using ordinary quantized standard MVT geometry and
the usual physical source maxzoom/overzoom convention. Native coordinate
restoration is not a MapLibre geometry extension or a generic promise of
losslessness. The reserved scalar is not advertised as a styleable field;
existing authorized raw MVT access controls still apply. Unsupported
native style translation is explicitly reported.

## Verification

The independent real PostgreSQL proof uses actual off-grid, equal-priority
and crossing-seam points and compares the native shared point markers,
labels, combined marker/text, and historical glyph selection to original
WKB coordinates at adjacent z22 targets using z17 covering keys. All
eight native comparisons had zero changed pixels and identical selected
counts. Ordinary quantized coarse geometry changed 82–1444 pixels in
these fixtures. A compact coordinate scalar used 29 dictionary values
versus 40 for a numeric coordinate pair, at the cost of roughly 200 raw
bytes for this small fixture. These are controlled CPU/SQL fixture results,
not a blanket size, throughput or old 9-decimal JSON pixel parity claim.

Set `MAP_TEGOLA_EXACT_POINT_PREVIEW=1` for explicitly authorized tests.
Prepare the saved project sources and activate the verified new
generation with the explicit quantized-preview approval. Unmodified
legacy active generations are not implicitly rewritten. Recompile sources
to adopt this profile; do not delete any old cache or PBF to do so.
