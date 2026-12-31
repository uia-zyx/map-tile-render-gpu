# Optional illustrated building appearances

Enable on a saved building layer via the 3D object style (or the JSON
property below). Existing styles without this property retain their previous
uniform extrusion and 2D rendering does not change.

```json
"building_appearance": {
  "seed": 1,
  "variation": 0.8,
  "roof_shape": "auto",
  "roof_texture": true,
  "facade_windows": true,
  "detail_zoom": 18
}
```

Source tags `building`, `roof:shape`, `roof:material`, `roof:colour`/
`roof:color`, `building:material` and `building:colour`/`building:color`
are optional hints. They can come from top-level attributes or nested tags.
Source colour supports a bounded set of named hues or six-digit hex.
In their absence, stable full-footprint and seed hashing selects plausible
neutral paint (ceramic/metal/flat concrete, brick/wood/masonry/glass).
A user-specified 3D colour acts as a tint. No actual building material,
appearance or condition is asserted when the source doesn't provide it.

Flat, gabled, hipped and shed roof geometry is supported for four-corner
convex orthogonal footprints (including rotated buildings). Nonrectangular
or holed buildings retain their source triangulated flat roof and walls.
The supplied maximum height and original footprint are preserved. Roof
pitch and window placement are illustrated, not authoritative. Other roof
shapes, dormers, chimneys and separate building parts are not reconstructed.

Roof panel albedo uses at most ten strips per roof plane. Facades optionally
use bounded mesh window paint, not openings or photographed textures.
At low zoom, the roof/facade base colour remains and extra panel/window mesh
is skipped. Facades have at most 32 detailed window cells per building (only
up to eight external/internal edges), with physical window size and pixel
thresholds. Complex curved outlines retain material paint without detail.
CPU, GPU and live mesh all consume the same geometry; GPU material textures
are a separate PBR layer. The global 3D scene triangle limit still applies.

OSM data requires the source attribution, and synthetic visualizations must
not be represented as actual drone or satellite imagery.

## Rooftop-detail iteration

When `roof_texture` is enabled at/above `detail_zoom`, a sufficiently large
flat-roof footprint may carry up to ten seeded illustrative equipment forms:
metal HVAC housings/grilles, vents, skylights, utility boxes, roof-membrane
patches and a narrow parapet-like strip. The candidate search is limited to 64
attempts and skips complex footprints over 160 ring coordinates. An oriented
rectangle must lie wholly inside the original building, with a clearance
margin; exact segment/rectangle rejection excludes concave edges and internal
courtyards. Equipment never overlaps other units. Detail visibility and size are
also limited by projected pixel footprint.

To preserve the existing supplied/estimated maximum building height, the
illustrative flat deck is lowered by at most 1.35 actual metres (and at most
12% of the existing height) only if a unit reaches the previous maximum. All
geometry remains inside the source footprint and below or at the existing
height. Roof detail disabled leaves the normal flat extrusion. The precise
equipment position, deck height, roof condition and material are not measured
by this renderer; never present them as observations.

Large complex roof facets may be split into up to eight groups of four
subtriangles with small seed-based albedo changes. Explicit valid roof/facade
colour tags retain priority over the style tint; copper and known vegetated
roof materials have their own restrained paint palettes. GPU per-layer PBR
still supplies roughness/texture; the equipment itself is native geometry and
palette colour, not photographic surface reconstruction.

## Physical material charts

`building_appearance` also supports:
- `roof_material` and `wall_material`: `auto` (default), `tiles`, `metal`,
  `copper`, `concrete`, `bitumen`, `stone`, `vegetation`, `brick`,
  `stucco`, `wood`, `glass`.
- `texture_scale`: 0.25–4 multiplier of the profile's real-world repeat
  length (default 1). Stone/brick repeat at 2 m, vegetation at 8 m, other
  profiles at 4 m. Texture scale is not a screen pixel or Mercator metre.
- `surface_texture`: true by default, false disables the micro-pattern but
  retains material classification/palette and physical roof geometry.
  This is independent of `roof_texture` (roof panels/illustrative structures).

An explicit material choice wins over an OSM material tag; auto uses supported
source tags then a deterministic fallback from building class, area, roof
shape and seed. Explicit source colour tags still win over palette fallback.
Window faces have explicit glass semantics, while rooftop equipment receives
its own metal, glass, membrane or concrete type rather than inherited
roof/facade texture. There are no inferred actual measured materials.

Each face has an optional typed chart with three UV pairs computed from the
original building-local full geometry in f64. Mercator scale is removed
before physical repeat length; a pitched roof follows its sloping face plane
and a wall follows its tangent and vertical axis. Stable phase, shared
vertices, no arbitrary global repeating world origin, and preserved charts
through DEM grounding prevent tile-boundary discontinuities. The native CPU
reference uses per-pixel, frequency-filtered procedural seams/roughness
appearance and albedo variation; the GPU backend may use compatible licensed
photoscan derivatives and tangent normals instead. They are illustrative
textures, not a reconstruction of actual roof conditions. GPU/CPU pixel output
need not match, and real orthorectified raster albedo keeps its explicit
source blend semantics. Live GLB export can retain palette/geometry even
when no corresponding microtexture material is exported.

## Simple 3D Buildings (source parts and relative height)

The renderer recognizes valid `building:part` independently of a
`building` tag, including nested source tags. Source geometry and 2D
styles remain unchanged. `min_height` specifies the suspended lower
elevation, while `height` specifies the top relative to ground, not the
part's thickness. Where explicit metre heights are missing,
`building:min_level` and `building:levels` use the configured floor height;
levels include skipped lower floors and exclude the roof. Positive
`roof:levels` counts are estimated using the same floor height only when
explicit `roof:height` is absent. If the total top is inferred from levels,
roof height is added; a supplied total height is never increased by roof
height. Contradictory base/top values cannot emit a valid part.

The raised volume has its own closed underside and translated flat cast
shadow. With a DEM, both base and top remain above the renderer's existing
highest sampled building foundation reference, **not** absolute heights
or flattened-to-ground columns. Each source part still uses its own sampled
ground reference, so detached or irregularly sloped compound parts do not
claim a shared measured survey datum. The 300 m real height and mesh work
limits remain.

An explicitly supplied valid roof height, ridge orientation
(`along`/`across`) and numeric/cardinal downhill direction are used on
supported rectangular gabled, hipped and skillion/shed roofs when building
appearance is enabled. Unknown shapes such as half-hipped, nonrectangular
footprints and unsupported dimensions keep the established flat/illustrative
fallback. An invalid rise cannot exceed the source volume. No inference of
unmapped roof orientations is represented as measured data.

A whole outline is suppressed for 3D only if the **same available source**
provides visible ground-starting parts that mathematically prove complete
replacement. The exact triangulated footprint (including holes) is used:
either one wholly contained part has equal area, or disjoint wholly
contained parts sum to the entire parent area. Partial, overlapping,
raised-only, malformed, hidden, different-layer and computationally
ambiguous cases retain the parent. The bounded proof (24 candidates, 384
triangles per geometry, 250,000 triangle-pair checks per source append)
never rewrites data, synthesizes missing parts or hides a partially
represented building. Source SQL/remote data that is clipped before this
stage may fail the proof and therefore retain its parent.

OSM data semantics: [Simple 3D Buildings](https://wiki.openstreetmap.org/wiki/Simple_3D_buildings),
[`building:levels`](https://wiki.openstreetmap.org/wiki/Building%3Alevels),
[`roof:height`](https://wiki.openstreetmap.org/wiki/Key%3Aroof%3Aheight),
[`roof:direction`](https://wiki.openstreetmap.org/wiki/Key%3Aroof%3Adirection).
