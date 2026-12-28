# Original style variant library

The existing 63 curated geometry presets remain first. The additional library generates 17,212 distinct geometry-specific appearance recipes from 54 curated role designs, 20 named colour transforms, and 16 weight/symbol/stroke/fill treatments, after deduplicating the effective visual paint. These are native style variants, **not** 17,212 separately hand-authored official map styles or complete tile projects. No source-specific field assumptions are added. Choose a palette and role by category, text or geometry; use a copy in the draft and retain the layer's existing constraints. Export a native template JSON as before. SVG card previews are browser illustrations, not authoritative rendered native tiles. No third-party requests or raw imported SVG markup are involved.

The in-memory index for the selected geometry is created lazily when the gallery is first opened; a known polygon, line, or point never indexes the other families until needed. Layers of unknown or mixed geometry may use all three indexes. Only compact descriptions, flags and recipe coordinates are retained, and at most 24 style objects and SVG previews are materialized per page. Category, palette and geometry/capability constraints run before materialization. English and Russian names are searchable. Existing user and project template tabs remain independent.

## Provenance

All added recipes use original code-generated colours, symbol dimensions, dashes and hatches; no third-party maps, icons or proprietary legend artwork were copied. The source code and assets follow the project's existing license. General cartographic conventions are informed by the following official sources:

- [OpenStreetMap Carto source and CC0 license](https://github.com/openstreetmap-carto/openstreetmap-carto/blob/master/LICENSE.txt). Carto is separately CC0; OpenStreetMap data remains subject to its own licensing and attribution.
- [MapLibre GL JS license](https://github.com/maplibre/maplibre-gl-js/blob/main/LICENSE.txt). The renderer's BSD license does not itself grant rights to independently sourced styles, sprite sheets, data or fonts. The existing MapLibre JSON importer remains explicit and does not fetch remote resources.
- [Mapnik source](https://github.com/mapnik/mapnik) and [USGS topographic symbol principles](https://www.usgs.gov/educational-resources/topographic-map-symbols). USGS [copyright guidance](https://www.usgs.gov/faqs/are-usgs-topographic-maps-copyrighted) notes third-party licensed data in some US Topo maps. No official symbols or map reproductions are included by this generator.

Names are neutral use descriptions, not claims of official-standard compliance, certified accessibility, or national style reproduction. Existing manually authored project examples and renderer styles are not replaced.
