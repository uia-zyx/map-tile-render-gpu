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
