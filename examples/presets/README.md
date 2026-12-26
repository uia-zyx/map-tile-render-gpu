# Four reusable civilian cartographic presets

The JSON templates contain only editable presentation and configured source
aliases. The regional example applies them to its verified data catalogue
without replacing source paths, database tables or geographic extents.
The four templates preserve the original civilian color and symbol library.

| Preset | Design |
|---|---|
| `russian-topo.json` | Civilian Soviet-inspired map: near-black outlines, dark blue hydrography, turquoise water, brown elevation contours, orange primary roads/built fabric, muted vegetation at z0–9; at z10–22, opaque white paper with gentle DSM shading. Built-up quarters at z10–14 and individual buildings use evidence-based orange, yellow, green or neutral gray. |
| `osm-overview.json` | Ordinary street-map-inspired style: restrained pastels, pink-grey buildings, white minor streets, warm high-class road fills, muted blue water; contours/height labels/hillshade hidden. |
| `usgs-civil.json` | USGS-inspired civil topography: green vegetation, blue hydrography, brown relief, strong dark local roads and red major roads, charcoal point marks. |
| `european-topo.json` | European hiking/topo inspired by IGN and Swiss mapping: stronger shaded relief, orange-brown contours, green woodland, neutral building fills, clear warm road hierarchy. |

## Use a style in Studio

Launch the [regional example](../README.md), then create a project and select
one of the four presets. The equivalent request is
`POST /api/projects/<slug>` with
`{"title":"My region","preset":"russian-topo"}`.
The engine keeps the operator's configured sources, scale partitions,
categorical geometry and generalization, and installs the scoped immutable
SVG library. Existing projects are not overwritten. The bundled alias
templates are source-independent styling references; do not use them as a
standalone executable geographical configuration.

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
actual geodata attribution from the operator configuration is preserved.

## Neutral light and dark maps (direct regional catalogue)

Two additional selectable presets, **Светлая карта / Light map** (`city-light`)
and **Тёмная карта / Dark map** (`city-night`), are implemented as explicit
appearance palettes in `src/builtin_urban_style.rs`. Create a new project from
one of them via the same preset picker or the scoped project API. They require
the matching configured regional catalogue (including its two vector paper
background aliases), and are not installed into an arbitrary source catalogue.
The original four seeded projects and every previously saved project are
untouched; the new palettes are opt-in.

* Light: warm off-white ground, sage green parks and woodland, muted blue
  water, grey building footprints and a warm, graded road hierarchy.
* Dark: deep slate ground, cooler forest/water, quiet mid-tone buildings
  and subdued warm arterial roads with pale labels. No neon test colors.

Both palettes retain the source aliases, tables, queries, source-derived
feature zoom and generalization. The prior default's categorical fill and
road color masks are appearance, so these two new presets intentionally use
uniform building/land colors and independent road casings. Roads increase in
width with zoom, settlement names are prominent, minor street names appear
later and repeat less often. Terrain, miscellaneous linework and the densest
point-detail layers are off by default, but are still present and may be
enabled individually; no geographic data is removed.

Native CI produces the exact old and new styles at identical geographic
extents in real Tula data (z14/15/16), preserving the returned PNG bytes and
a source/extent/hash manifest. The same test independently checks exact XYZ
and WMS pixels on an aligned tile, visible major roads/buildings, identical
configured bindings/ranges and that old saved projects remain unchanged.

## Soviet-inspired civilian topography / Советская топография

The additional explicit preset `soviet-civil` is separate from the existing
Russian default. Its original civilian paint is inspired by the broad visual
hierarchy of historic reference sheets: pale cream paper, flat spring-green
woodland, cyan hydrography, thin warm-brown contours (thicker index lines),
dark footprints, fine dark-cased cream/ochre roads, sober paths and rail,
compact Cyrillic-capable serif place names and readable water labels.

The matched regional catalogue and original source zoom limits are retained.
Colored relief and hillshade are off initially, so real/native contour lines
remain visually clear; re-enable relief manually if desired. Contours and
spot heights appear only when the imported region contains real DEM-derived
data, and only at the already configured source zooms. No DEM means no
fabricated terrain, elevations or contours.

The wetland hatch is a separate paint leaf using the existing configured
water alias, with an additional typed predicate `category = wetland` for the
direct regional catalogue (or `natural = wetland` for the classic source).
It retains the original configured water predicate and zoom range. Blue
horizontal strokes are applied only to actual selected wetland polygons; no
wetland records means no hatch. Water remains cyan. No tactical signs,
historical geography, survey accuracy, military information, official
certification or official map-symbol emulation is claimed.

The actual regional CI produces paired native WMS images at nominal projected
1:50,000 and 1:100,000 (0.28 mm pixel) and detailed z15/z16 views with source
attribution, geographic extents, real DEM availability and exact PNG hashes.
The WMS denominator is not local ground scale; print frame/graticule remain
the independent existing sheet export. A second real PBF-only test proves
that the same style works without inventing contours. Existing projects and
the four legacy auto-seeded presets remain unchanged.

### Hydrography and historical names

The optional Soviet-inspired preset reads actual waterway classes: river,
canal, stream, ditch and drain receive distinct thin blue widths. Recognized
Flex line names use `tags.name` (not the fallback `ref`); classic osm2pgsql
uses the actual `name` column. A missing default name tag is deliberately not
replaced with a guessed label. River labels use the existing global-phase
line anchoring and tangent, lifted to the actual overview/detail zoom ranges.
Named water polygons use compact blue italic type. On the detail-place source,
three disjoint paint classes preserve the configured source filters and zoom
rules: major/other settlements, towns/villages/hamlets (shared T-132 face), and localities/neighbourhoods use distinct roles and size hierarchy. The shared T-132 group keeps the default preset within the native 32-layer WMS/XYZ constraint at all zooms. Locally installed exact verified TopoFonts files are selected when available; otherwise named open fonts are retained. See [Historical fonts](../../docs/HISTORICAL_FONTS.md). The same row is not
rendered by two classes. DEM altitude labels explicitly require a numeric
`ELEV`; the no-DEM example does not add a height source. All of these choices
are regular editable layer styles/typed filters, not editor-wide conventions.

The native smoke probes actual source categories and names in a read-only
PostGIS transaction, compares the same real river geometry and exact bounds
with/without its actual label, and checks adjacent native WMS/XYZ parity.

### Extended historical civilian profile

`historical-civil-catalog.json` is loaded by the Rust preset builder, not a
standalone demonstration or a dead legend. Its 91 distinct regional
layer/category entries drive five area profiles (settlement and cultivated
land, greenery, woodland, exposed ground and ordinary civic areas), four
ordered line profiles (railways, paths, administrative divisions, public
transport platforms/recreation tracks/tree rows), three existing road
hierarchies and three only-tagged hatch overlays. Dimensions are native
screen pixels, with explicit zoom visibility and configured source filters.
It is an original interpretation of the supplied 1983 1:200 000/1:500 000
reference tables (PDF pages 11–13, 21–24), not certified to those tables or
1:50 000 dimensions. Existing hydrography, numerical DEM spot elevations and
real settlement names remain intact. Human settlements and village polygons
are warm cream/beige, separate from the green woodland classes; footprints
use dark ink, with no manufactured settlement boundaries.

The regional Flex contract uses only its actual scalar `kind`/`category` and
retained `tags.admin_level`; classic osm2pgsql uses its explicit `landuse`,
`highway`, `railway`, `admin_level` column contracts where meaningful, without
pretending its multiple vegetation columns equal the Flex category. The
original configured source alias, layer zoom boundaries and administrator
filter stay in force. Known category-specific paint zooms are editable; tagged
farmland can remain visible at detail levels. Optional area hatches query only
classes that match the original source. Line passes reuse one source query.
Unknown/unmapped soil subclasses, species, vegetation density, electrical
railway attributes and source-excluded classes are not invented. The civil
profile deliberately does not implement protective, passability, tactical,
defensive or military signs. The separate point/label catalogs and later fonts
can be integrated independently.

`historical_catalog_probe.sql` executes only read-only queries against the
imported source and records every declared category as present or absent.
`historical_catalog_smoke.py` checks the materialized runtime profile, renders
actual bounded feature samples and compares the same named village polygon
and black footprints before/after at exact native bounds. No test creates
extra geometry, copies the map reference geography, or asserts missing source
features have been rendered. Existing projects are never updated by this
optional preset.

### Compact historical-inspired point marks

The fresh Soviet-inspired project selects the original compact geometric
point profile (editor: **Points → Automatic symbol by feature class →
Compact geometric signs**). Fifteen neutral everyday-object classes use dark
9–12 px silhouettes and a thin 0.8 px white alpha outline. This is a new,
non-certified presentation inspired by historic cartography, not a copied
official or tactical legend. Marker size is constant above each class's
zoom threshold; existing source/detail gates remain in force. Circles,
stems, rings, crosses, simple roof/rail/pedestal outlines are original
geometry rather than picture-style POI logos.

A real scalar OSM tag or nested `tags` value must match the specific
allowlisted pair. Names, category/kind alone and proximity are not used to
guess a point. Unknown objects get no fallback. Explicit military/bunker
tags are excluded. Points are never derived from polygon or line centroids.
The managed `planet_osm_point` local/detail queries are narrowed with typed
project predicates intersected with their original configured catalogue
filters; classic direct table style uses common scalar point tag columns
and still needs only the three configured planet_osm geometry tables.
Existing projects and original geographical data remain untouched.

CI reads actual imported point-tag counts (including zero counts) and renders
one actual representative for each present class with an exact id predicate,
compares prior dot paint to the tiny silhouette and exact native WMS/XYZ
output. A neutral dark preview background merely magnifies the actual
rendered RGBA silhouette and reveals its non-rectangular white halo.
Class absence is never represented by invented geography.

## Swiss-inspired and USGS-inspired topography

Two further optional project presets use the same verified regional
catalogue and existing paper/detail partitions: **European topography ·
Swiss-inspired** (`swiss-topo`) and **American topography · USGS-inspired**
(`us-topo`). They do not replace the legacy `european-topo`, `usgs-civil`,
or saved projects. Both work with the available registered actual regional
data, and a fresh project can be created from the picker or the equivalent
project POST request.

| Design | Swiss-inspired | USGS-inspired |
|---|---|---|
| Typography | Open DejaVu Sans Condensed, serif water/relief labels | Open Liberation Sans, Noto Serif italic water names |
| Land & settlement | Warm pale paper, patterned woodland at detail, subtle neutral built areas | White paper, solid woodland tint, pale pink developed areas, black structures |
| Transportation | Warm cased primary/secondary routes; fine cased local routes; long railroad marks and dashed paths | Red arterial routes, pale cased secondary routes, thin single dark local roads, short-dot paths and distinct railway rhythm |
| Elevation | Brown thick index contours and upper-left (315°) real DEM illumination | Brown thick index contours, no default hypsometric tint or shade |
| Hydrography | Saturated blue water/streams and sparse blue wetland hatch | Blue water/streams and denser blue wetland hatch |
| Points | Circular settlement marks, diamond spot-height marks, colored original category symbols | Square settlement marks, circle spot-height marks, original monochrome category symbols |

The paint conventions are original approximations of civilian series, not
copies of official artwork or certified national map products. Switzerland's
National Map 1:25,000 is a specific European design reference, not a single
European standard. USGS US Topo and historical civilian map legends supply the
American design inspiration. No proprietary national typeface, route-number
shield, survey grid, or official map symbol asset is copied. The style uses
installed redistributable fonts and the repository's original assets. Actual
elevations remain **metres** in both profiles; no assumed conversion to US
units or surveying datum, and no inferred water, geology, or road surface
attributes. The two profiles do not generate rock hachures, glacier geometry
or specialized US public-land survey features from unrelated tags.

The extra wetland layer uses exactly the existing registered water source and
adds an actual `category = wetland` (regional Flex import) or
`natural = wetland` (classic source) condition. If no rows exist it is
transparent. Geographic bbox, source filters, scale visibility constraints
and data storage remain unchanged; all styling and threshold settings are
editable within the project. Real DEM shading and contours are only available
when the operator imports a numeric DEM. The native integration fixture
renders a real checksummed Tula extract (Russia) with and without Copernicus
DEM, at identical 512×512 extent/zoom, before and after each profile; it is
**not** a geographic US or Swiss demo. Exact WMS/XYZ parity and existing
project preservation are tested. See `examples/global_topo_smoke.py`.

Primary reference documents (design guidance, not bundled map assets):

- [swisstopo National Map 1:25,000](https://www.swisstopo.admin.ch/en/national-map-1-25000)
- [swisstopo Map Content](https://www.swisstopo.admin.ch/en/map-content)
- [swisstopo conventional signs](https://www.swisstopo.admin.ch/dam/en/sd-web/JZtdYEQKyDSy/Symbols_EN.pdf)
- [USGS US Topo Cartographic Specifications](https://www.usgs.gov/ngp-standards-and-specifications/us-topo-cartographic-specifications)
- [USGS Topographic Map Symbols](https://www.usgs.gov/educational-resources/topographic-map-symbols)

**RU:** Два независимых дополнительных оформления: швейцарский национальный
стиль как европейский ориентир и гражданское оформление по мотивам USGS.
Это авторские интерпретации (не официальные карты), работающие на реальных
подключённых геоданных; прежние шаблоны и проекты сохраняются. Швейцарская
карта использует реальный теневой рельеф, американская — обычные горизонтали
и плоскую зелёную растительность; данные высот остаются в метрах. Болота
отображаются только при наличии соответствующего исходного признака.
