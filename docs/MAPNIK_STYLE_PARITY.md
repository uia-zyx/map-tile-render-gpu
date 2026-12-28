# Mapnik styling capability map (v4.4.0)

Initial audit baseline: RustMap Studio `cb8c34ca6c27f1f7b44998831615dc81efe4381e`, tree `9b73b0a519539615946f20d92be67680e92cd7d8`. Reconciled on current main `e4a510e5c1b3fb99c35fba0aa8152263c441541e`, tree `3e728a85363008e2ff184f422c25956f68f083f0`: confirmed no delta in audited engine/style, SDK, blend selector or type paths. Comparison is semantic, not XML compatibility or byte-for-byte Mapnik output. Mapnik's old wiki describes legacy versions; current release [v4.4.0](https://github.com/mapnik/mapnik/releases/tag/v4.4.0) is authoritative where it differs. Use [symbolizer keys](https://raw.githubusercontent.com/mapnik/mapnik/v4.4.0/include/mapnik/symbolizer_keys.hpp), [compositing enum](https://raw.githubusercontent.com/mapnik/mapnik/v4.4.0/include/mapnik/image_compositing.hpp), [symbology matrix](https://github.com/mapnik/mapnik/wiki/SymbologySupport), [filters](https://github.com/mapnik/mapnik/wiki/Filter), [text](https://github.com/mapnik/mapnik/wiki/TextSymbolizer), [markers](https://github.com/mapnik/mapnik/wiki/MarkersSymbolizer), [line](https://github.com/mapnik/mapnik/wiki/LineSymbolizer), [polygon](https://github.com/mapnik/mapnik/wiki/PolygonSymbolizer), [raster](https://github.com/mapnik/mapnik/wiki/RasterSymbolizer), and [Point](https://github.com/mapnik/mapnik/wiki/PointSymbolizer). This is an independently authored capability inventory, not copied LGPL implementation or original Mapnik assets.

Status: **E** supported equivalent for the indicated scope; **P** partial/different semantics; **M** missing/unverified and never advertised as supported. Rust native SDK (R) currently renders local vector `Style`, no remote/project raster/mask/image references; Python (Pya) uses server HTTP and transparent native JSON, not in-process rendering. UI (U) means a saved/typed control, not that every Mapnik property is exposed. Source references use project-relative paths; actual fixture docs linked below. Server (S) means native shared PNG/WMS, not browser MVT preview.

| Capability / Mapnik surface | Status, current RustMap contract | R / Pya / U |
|---|---|---|
| Polygon fill and stroke RGBA, opacity | E: `geometry::Style`, per-feature color/alpha, polygon_fills | R/S/Pya/U |
| Polygon patterns (image repeat, local/global alignment, transform) | P: `pattern`, global repeat, bounded immutable SVG→PNG assets, hatch, stacked fills, no full transform grammar | S/Pya/U; R excludes project assets |
| Polygon gamma and gamma method | M: no per-symbol edge coverage/gamma rasterizer | none |
| Polygon clip | P: tile clipping and spatial mask, no per-symbol clip switch | S/Pya/U |
| Line basic color, width, opacity | E: stroke RGBA, width | R/S/Pya/U |
| Line cap/join/miter | E bounded: cap/join/miter_limit | R/S/Pya/U |
| Line dash array and phase | E bounded: `dash_pattern`; legacy pair remains | R/S/Pya/U |
| Line casing, road grade/width | E native enhancement; not XML emulation | R/S/Pya/U |
| Parallel geometric line offset, line rasterizer | M; no false offset control; pixel text offset is not geometry offset | none |
| LinePatternSymbolizer, pattern following line, spacing offset, image transform | M: polygon repeat and dash do not provide this | none |
| Geometry simplification tolerance/algorithm and clipping | P: source/geometry generalization and BBOX, not arbitrary selectable Mapnik algorithm/clip kwarg | R/S/Pya/U |
| Geometry smoothing, algorithm, affine transforms, extend | M: no exact smoothing or transform language | none |
| PointSymbolizer point primitive/size/fill/stroke | E: geometric shape, radius, point outline | R/S/Pya/U |
| MarkersSymbolizer SVG/PNG file, size, anchor, angle, opacity | P: immutable stored asset, square size, explicit DPI, center/bottom, angle; no arbitrary URL, native facade does not resolve asset | S/Pya/U; R primitive only |
| Marker repeated placements along line, vertex, polygon interior, multipolicy, direction, spacing/error | M: line text placement is not marker placement | none |
| Marker composed symbol | P: up to eight geometric components with independent offset/rotation/color, no arbitrary image component | R/S/Pya/U |
| Marker overlap/ignore placement, collision padding | P: `point_declutter`, priority and spacing, no full Mapnik per-symbol policy | R/S/Pya/U |
| TextSymbolizer field, font, style, size/color/halo, suffix, multi-line | E/P: `LabelStyle`, automatic script shaping, curated fonts, simple extra lines, bounded field parsing (no full Format/Layout node) | R/S/Pya/U |
| Text placement, curved line, repeat, angle, offsets, priority | P: auto/point/line/polygon and tangent/follow_curve, bounds/turn checks, explicit fields; no exhaustive alternative placement policy | R/S/Pya/U |
| Text spacing, character/line spacing, text transform, wrap/justify, horizontal/vertical alignment, upright, direction, avoid_edges, largest_box_only, minimum_path_length, repeat_key/text_offset | P/M: existing repeat, collision and curve checks cover only subset, not each independently configurable property | S/Pya/U subset |
| Text halo width/color; halo gamma/transform/rasterizer/compositing | P: color/width; no separate gamma, affine halo transform or halo comp mode | R/S/Pya/U |
| ShieldSymbolizer | P: rectangular label background (color/padding); no coupled graphic+text placement, shield dx/dy/unlock_image | R/S/Pya/U subset |
| RasterSymbolizer band selection, range, gamma, nodata/alpha | P: `RasterDisplaySettings` fixed stretch/gamma/RGB key and existing GDAL alpha; source colorizer/NoData semantics constrained | S/Pya/U; R not raster |
| Raster scaling kernel/filter factor/mesh size/premultiplied/colorizer stops | P/M: fixed source processing/resampling and terrain color map, no all arbitrary resampler/colorizer controls | S/Pya/U subset |
| BuildingSymbolizer 2.5D height/extrusion/faces | M: existing building aggregation is not extrusion | none |
| GroupSymbolizer, group properties/columns/start, nested symbolizer grouping | P: query/layer groups and ordered symbol passes, not grouped label geometry or layout | S/Pya/U subset |
| DebugSymbolizer, dot/arc/radius symbolizer | P/M: debug receipts/diagnostics and primitive point; no debug collision boxes or arc sector stroke/radius semantics | R/S/Pya/U subset |
| Rule min/max scale denominator | E: layer scale; P on per-symbol passes (zoom only), no exact XML handling | S/Pya/U; R zoom |
| Rule Filter, ElseFilter, AlsoFilter, filter-mode | P: typed condition tree and sequential paint rules + fallback; ordered cross-feature `symbol_passes` applies fill/stroke/dash only. No full arbitrary Symbolizer list/Mapnik all/first/also semantics | R/S/Pya/U subset |
| Expression comparison, logical branch, match/interpolation/coercion | P: bounded field/parsed field/zoom inputs, equality/order/null, Boolean tree, case/rules, match/step/interpolate, typed fill/stroke/point/width/radius/opacity. No arithmetic AST, regex, string funcs, date/array ops or arbitrary per-property expressions | R/S/Pya/U subset |
| Style and layer opacity/source-over | E: shared compositor, isolated non-normal layers, layer order; no destructive PD semantics | S/Pya/U; R local compositing in this stage |
| W3C advanced source-over blending | Baseline P: 7/16; this stage extends `engine/blend.rs` to 16 modes, preserving existing straight-alpha encoded RGB and normal arithmetic | R/S/Pya/U after actual gates |
| Other Mapnik comp-op (clear/src/dst/dst-over/in/out/atop/xor/plus/minus, contrast/invert variants, grain, value, linear dodge/burn, divide) | M: destructive whole-image operations need explicit isolated-layer/group coverage policy; Mapnik `value` not assumed equal W3C luminosity | none |
| Style image-filters, direct-image-filters, filter inflation, gamma/blur/sharpen/edge/color transforms | M: raster stretch/hillshade is not arbitrary image filter pipeline | none |
| Style format interchange (XML import/export, FontSet, Mapnik file URIs) | M: RustMap JSON contract, safe assets, style catalog and API only. No XML execution or external path fetching | none |

Implementation evidence to inspect: [point/line](POINT_LINE_COMPONENTS.md), [polygon fills](POLYGON_FILLS.md), [patterns](PATTERN_SYMBOLS.md), [point image](POINT_IMAGE_SYMBOLS.md), [label layout](LABEL_APPEARANCE.md), [curves](curved-labels.md), [symbol passes](SYMBOL_PASSES.md), [rule tree](RULE_TREE.md), [scale](SCALE_CARTOGRAPHY.md), [raster](RASTER_APPEARANCE.md), [layer composition](layer-composition.md), [spatial masks](SPATIAL_MASKS.md). Tests in `src/engine/{geometry,blend,polygon_fill}.rs`, `src/style/{style_expr,labels,marker,pattern,raster_display}.rs` and actual server fixture scripts. Coverage means implementation present, not proof of every Mapnik property or physical GPU.

Priority after this blend stage: (1) universal non-recursive typed symbolizer passes and per-rule scale, marker path placements and safe affine offset; (2) expression arithmetic/string predicates with strict depth/work limits; (3) rich labels/shields and safe raster resampling/colorizer; (4) image filters and explicit bounded compositing groups; (5) 2.5D building and supported-subset Mapnik style conversion with unsupported-property diagnostics. Each stage must test visible pixels and saved/preview parity; no accepting a field that is ignored. Cache keys must include actual derived style not query-source policy.

The machine-readable [per-key audit](mapnik-symbolizer-key-audit.tsv) enumerates all 81 public symbolizer keys from the pinned v4.4.0 header (excluding its internal sentinel). This complements the symbolizer families above; E is only equivalent within the documented native scope, not full XML compatibility.
