# Style template library

Open **Map & styles → select a vector layer → Style templates**. Ready-made
appearance presets are filtered by point / line / polygon. Choose a card to
copy its paint into an undoable draft, then Apply and Save the project. The
target layer's source, query, feature filter and feature zoom remain unchanged.
Built-ins preserve existing labels and generalization controls. The SVG card
preview is illustrative; the real server renders the applied draft.

"My templates" saves copies in browser localStorage. Self-contained templates
are shared between projects in the same browser origin; those referencing a
project mask or uploaded pattern/marker asset stay scoped to the project. Old
scope-specific templates are read and migrated on save. No automatic eviction
of existing templates; limit 100 portable and 100 project-scoped entries.
Project linked styles remain in the project itself and can be copied into an
independent draft without changing a shared definition.

## Import and export

Upload a native RustMap template JSON or a **MapLibre Style Spec v8 JSON**
from another application. The native format exports one self-contained visual
template, validated on import with bounded size and recognized properties.
Project-linked masks and image/sprite asset references are not self-contained.

MapLibre import extracts appearance from supported style layer types into
independent templates, not new map layers:

- fill: color, opacity, outline color
- line: color, width, opacity, two-value dash array converted from
  width-relative units, supported static cap/join
- circle: color, radius, opacity, supported static outline
- symbol: simple property-based text field, constant text color, size,
  halo and opacity, point or line placement
- typed match, step, linear interpolate on simple property/zoom inputs
  for compatible visual properties

Supported literal colors include hex, numeric RGB(A), selected basic names.
Constant opacity is composed with alpha. Rich expressions, custom sprite
symbols, remote assets, font stacks, arbitrary filter expressions, layer
visibilities, zoom bounds, 3D, heatmap and raster style layers are not
translated in this subset; the import reports skipped layers and unsupported
properties. Existing templates are not overwritten on a name collision.
The importer **never uses** source, source-layer, URLs, source declarations,
sprite or glyph endpoints; no network request or data source registration is
performed when reading the file. The result is a draft styling template, so
review field names against the chosen local data. Full MapLibre interoperability
is not claimed. Source spec: https://maplibre.org/maplibre-style-spec/layers/.

RU/EN UI, copy/undo, local storage and safe import/export are independent of
the renderer backend. Verify native map result with the normal Apply/Save
workflow.
