# Monaco · 4 civilian cartographic presets

All four use the **same 26 configured map layers** from the actual Monaco PBF and
Copernicus DSM example. Every preset is an editable JSON **ProjectDraft**
with configured source aliases; it does not contain database secrets,
connection strings, new file paths, SQL or a new geometry catalog.

| Preset | Design |
|---|---|
| `russian-topo.json` | Civilian Soviet-inspired map: near-black outlines, dark blue hydrography, turquoise water, brown elevation contours, orange primary roads/built fabric, muted vegetation at z0–9; at z10–22, opaque white paper with gentle DSM shading. Built-up quarters at z10–14 and individual buildings use evidence-based orange, yellow, green or neutral gray. |
| `osm-overview.json` | Ordinary street-map-inspired style: restrained pastels, pink-grey buildings, white minor streets, warm high-class road fills, muted blue water; contours/height labels/hillshade hidden. |
| `usgs-civil.json` | USGS-inspired civil topography: green vegetation, blue hydrography, brown relief, strong dark local roads and red major roads, charcoal point marks. |
| `european-topo.json` | European hiking/topo inspired by IGN and Swiss mapping: stronger shaded relief, orange-brown contours, green woodland, neutral building fills, clear warm road hierarchy. |

## Start a standalone preset now

From `examples/osm-postgis`:

```bash
python materialize_preset.py --list
python materialize_preset.py --validate
python test_presets.py
python materialize_preset.py --preset russian-topo
MAP_EXAMPLE_CONFIG=config.russian-topo.json docker compose up --build -d
```

The materializer writes `config.<preset>.json` alongside the original config,
so relative DEM/vector paths remain unchanged in the example's read-only
Docker mount. It validates configured layer references, refuses source/geometry
replacement, checks style parameters and prevents widening the configured
source zoom intervals. Running again with identical data is idempotent;
`--force` replaces a differing generated config, never the base config.
Change the `--preset` and `MAP_EXAMPLE_CONFIG` name for the other three. New trusted base style generalization, building aggregation, point decluttering and font/priority options are preserved when a preset does not explicitly change them. The
example's pinned PBF/PostGIS DB is reused. No network tile provider is used.
The default example launch remains unchanged if `MAP_EXAMPLE_CONFIG` is unset.

The source drafts use the project API's configured source aliases. The
project create form offers the four presets when the Monaco configured
catalogue is available. The equivalent request is `POST /api/projects/<slug>`
with JSON `{"title":"Monaco","preset":"russian-topo"}`. The server validates
the primitive draft against configured source aliases and zoom limits,
installs the finite bundled library in the new project's private symbol
store, then activates the preset with normalized symbol references. Existing
projects are not overwritten. An ordinary project receives no automatic
built-in imports. `python materialize_preset.py --preset russian-topo --draft`
creates a primitive editable draft without the runtime-installed assets; the
explicit preset-create workflow applies the trusted SVG library.
For standalone configuration the materializer adds the `builtin_preset`
selector; the server normalizes assets into `MAP_PATTERNS_DIR` at startup.

## Scale and labels

The Russian preset alone activates `paper-background` and `hillshade-light`,
which use the existing vector fill and DSM overlay render paths. At z0–9
color relief and natural landcover are enabled; at z10–22 the white world rectangle
and 20% hillshade replace the color base. At z10–14, only the configured built-up categories of the landuse layer remain as cartographic foreground; countryside landcover stays off. The other three presets retain their
original 26 nodes. Existing saved projects are deliberately preserved: create
a fresh Russian preset project in the project picker to use the new default.

For each style, local streets and paths appear later than major roads;
settlement labels outrank detailed POIs; index contours appear earlier and
are larger than ordinary contours in terrain-oriented variants. The exact
visibility and label thresholds are editable in the JSON via `min_zoom`,
`max_zoom`, `label.min_zoom`, `label.max_zoom`, and `repeat_distance`. Sizes
(`style.width`, `style.radius`, `label.size`) are fixed screen pixels in
native XYZ rendering, not growing geographic objects. WMS may resample to
a different requested resolution. This implementation changes the visible
classes and label hierarchy by zoom; continuous width/size curves and paper
millimetre scale rules are a further renderer extension, not simulated by
misstating XYZ zoom as a geographic paper scale.

Contours/heights remain metres from the supplied DSM even for the
USGS-inspired version; the product neither converts to feet nor treats local
DSM extrema as surveyed control points. OSM road class is an actual source
attribute; pavement or access restrictions cannot be inferred merely from
road class, and those attributes are not in the demo import. The presets
separate major, secondary, local routes and walking paths without inventing
surface or legal access data. OSM-like retains a faint hypsometric base,
because the example does not have a complete polygon land/water background;
no external standard OSM tiles or copied CartoCSS are used.

Russian quarter colors use the derived, auditable `tags.map:quarter_class`
attribute and its `tags.map:quarter_basis` evidence: orange explicit positive
fireproof tags or a documented masonry/concrete proxy (not a certified rating),
yellow actual town/urban-type settlement tags, green actual village/hamlet,
neutral gray unknown. Only explicit settlement polygon containment can supply
settlement context; no nearest point, city-name or nearby-material inference.
Detailed buildings use the same palette and dark outlines. The explicit
`separate_feature_fill` aggregation option retains mixed-class boundaries.

## Civilian SVG asset library

The `symbols/` folder contains 84 original editable vectors, each with a
32×32 viewBox, simple safe static shape/path syntax, a stable suggested screen
size and anchor in `manifest.json`. Twelve are usable repeated polygon fills
(e.g. woodland, scrub, orchard, meadow, marsh, vineyard, rocky ground,
settlement stipple); 72 are civilian point symbols. All four presets now enable `civil_symbols`: **66 distinct original automatic signs**, including transport, services, crossings, entrances, and other features. The Russian style uses black ink. Major sites (hospital, railway station, church/place of worship, castle,
peak, lighthouse, harbour) enter from XYZ z14; less prominent classes enter at
z15–18. Signs retain their fixed nominal 10–14 px size on XYZ at every eligible
zoom. The same per-feature icon and associated text bounds participate in
priority selection, including across layers in shared mode. The automatic mode
matches exact normalized `category` or recognized raw OSM point tags; it does
not infer a sign from an object name or fabricate an anchor from a line or
polygon. When fallback is enabled, an unknown category uses the known kind or a generic sign; not-yet-eligible categories remain hidden. See [scale rules](../../../docs/SCALE_CARTOGRAPHY.md).

The example POI source now includes the finite civil category list even for
unnamed points. A fresh import recognizes additional OSM point tag families
such as `railway`, `natural`, `building`, `leisure` and `landuse`; existing
populated databases are not silently reimported or modified. Their existing
category rows still render with the new classification. A source must actually
contain a category to draw its sign. A library icon does not establish that a
well, spring, station, cemetery or other feature exists at any given location.

The other three presets retain their own general POI mark and the common
settlement/spot-height marks, with the automatic mode available in the point
style editor for any appropriate categorical point source. Disable automatic
mode and use the point asset library to override a selected layer with one
custom mark; or create category-filtered layers for individual custom symbols.
The three terrain-oriented presets use a forest fill pattern; the ordinary
street-map preserves a plain forest fill. Automatic signs use only the immutable
repository-owned SVGs normalized by the same safe decoder. Manual imported
assets remain private to their own project.
The pattern modal likewise offers the installed 12 fill patterns. After
selection, size, anchor, repeat distance, rotation and opacity remain editable.
Original source SVGs remain editable under version control; the import service
stores only an immutable normalized PNG for rendering. The library is installed
from a closed build-time registry, no paths/URLs/remote SVG are accepted by
preset creation, and another project cannot read these assets until its own
local install. Installation is content-addressed and idempotent on restart.
The current forest source combines vegetation classes; the presets use a
general forest pattern, not a claim about vegetation species. The library
contains generic civilian symbols; no tactical signs or copied source artwork.

## Cartographic references and limitations

* Private supplied reference: *Условные знаки для топографических карт
  масштабов 1:200 000 и 1:500 000*, 1983, table 26 (printed p.30). Its print
  ink families are black outlines, blue hydrography, turquoise water fill,
  brown relief, orange urban/paved-road fill, green woods/gardens, and purple
  selected characteristics. The palette uses approximate screen RGB sampled
  from the supplied scan, with small adjustments for monitor contrast; no
  scan page, swatch image or source artwork is published. Approximate scan
  RGB values are not measured official ink colorimetry and cannot guarantee
  calibrated print fidelity. Orange built symbols here are a presentation
  choice, not a claim about a place's population class.
* [OpenStreetMap Carto: own open CartoCSS project and design overview](https://github.com/openstreetmap-carto/openstreetmap-carto) and its [roads style source](https://github.com/openstreetmap-carto/openstreetmap-carto/blob/master/style/roads.mss): hierarchy, light area fills and increasingly detailed roads at higher zoom. Our styles are freshly defined, not copied style code or standard tile usage.
* [USGS US Topo cartographic symbol guide](https://www.usgs.gov/ngp-standards-and-specifications/us-topo-map-symbol-guide) and [Topographic Map Symbols](https://pubs.usgs.gov/gip/TopographicMapSymbols/topomapsymbols.pdf): broad civilian color and line conventions.
* [IGN map-reading guidance](https://www.ign.fr/mag/apprendre-lire-une-carte-en-cinq-etapes) and [swisstopo map content](https://www.swisstopo.admin.ch/en/map-content): detailed terrain/communications/paths, scale selection and shaded-relief conventions.

These are **original styles inspired by general cartographic conventions**,
not exact, certified replicas of the named services or official topographic
map sheets. No official marks or source artwork are redistributed. All
actual geodata attribution from the original Monaco config is preserved.
