# Optional 3D scene models

The independent server 3D renderer can place a small built-in CC0 mesh library
on a styled source layer. This never changes the original 2D layer or its cache.
Set `scene3d.assets` in a layer style (the 3D object panel exposes the same settings):

```json
{"asset":"forest_mix","placement":"scatter","spacing_m":12,"height_m":10,"seed":1,"min_zoom":15,"detail_zoom":20}
```

* Forests, grass, meadow and bushes: deterministic seeded world-grid points
  within the original visible polygons, excluding holes, deduplicated across
  overlapping parts of the same layer. Density is an EPSG:3857 grid spacing,
  not measured stems/hectare; its ground distance decreases at high latitude.
* Individual trees, house A/B, sedan, van and streetlight: use explicit source
  points only. The models are generic, not a reconstruction of actual buildings,
  cars, vegetation or lighting. Explicit 3D-building polygon footprints remain
  extruded as before and are never replaced with an unrelated house model.
* Below min_zoom models disappear while the polygon ground remains. At
  coarser zooms the grid grows to at least 10 pixels, crowns have eight facets
  and urban models are simplified; full geometry starts at detail_zoom, with
  very dense scatters still generalized until z21. Near tile edges the query
  extends by a bounded model/view/shadow margin.
* 16,384 candidate grid cells and 3,500 placements per source layer, maximum
  four million estimated containment operations in a polygon, and the renderer's
  global triangle/sample budget bound work. Too-dense requests report an error;
  zoom in, reduce density or increase detail zoom. This is not a forest survey.
* Meshes use vertex geometry plus baked per-triangle palette colours rather
  than full UV-mapped PBR textures. Streetlights are geometry, not physically
  simulated local light emitters.

## Source and redistribution

All eleven selected meshes are Kenney CC0. Source asset bytes and exact SHA-256,
upstream creator pages and pinned download URLs are recorded in
`src/engine/scene_assets/provenance.json`; the original Nature Kit license
notice accompanies the meshes. No premium packs, online runtime requests or
operator-supplied paths are used. `tools/convert_scene_assets.py` reproducibly
imports the verified source bytes, converts into z-up, centres the ground pivot,
quantizes vertices and stores palette colours. Nature colours were deliberately
retinted for cartographic contrast.

Models: oak (196 triangles), pine (78), broadleaf (114), bush (104), grass (132),
grass leaves (36), house A (1174), house B (1731), sedan (2032), van (2082), streetlight
(92). The packed JSON payload is approximately 205 KiB and parsed once per process.

The library demonstrates real authored source meshes, not photographic
appearance; synthetic imagery must not be presented as a real satellite image.
