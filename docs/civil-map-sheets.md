# Civil topographic map sheets

Operator Studio sheet export uses the **saved project** and its configured vector, raster, masks, symbols and shared global labels. It is not a historical facsimile or an official mapping product; no official seals, secrecy markings, fabricated elevation or implied survey accuracy. The three original collars follow familiar civil map conventions.

* **Soviet-inspired**: SK-42 / Pulkovo 1942 Gauss–Kruger 6° zone, e.g. EPSG:28407 (zone 7) for Tula, geographic ticks in Pulkovo 1942. Scales 1:25 000, 50 000, 100 000, 200 000. Custom rectangular projected extent, not official Soviet sheet nomenclature.
* **European metric**: 1:25 000, 50 000, 100 000, ETRS89 / UTM where within the registered EPSG area, otherwise an explicitly labelled WGS 84 / UTM adaptation (Tula uses EPSG:32637). European national standards are not universal; this is a generic metric collar, not an IGN product.
* **American 7.5-minute**: actual aligned geographic quadrangle in the selected datum, scale 1:24 000. NAD83 / UTM within applicable North American registered area, otherwise WGS 84 / UTM adaptation. The projected map is clipped to the actual densified quadrangle boundary and not stretched to square. Tula is not a USGS product.

References: [USGS quadrangles](https://www.usgs.gov/faqs/why-are-usgs-topographic-maps-called-quadrangles), [USGS US Topo specifications](https://www.usgs.gov/core-science-systems/ngp/ss/us-topo), [IGN metric cartography FAQ](https://www.ign.fr/institut/faq), [PROJ coordinate operation documentation](https://proj.org/en/stable/apps/projinfo.html). EPSG projection/area metadata comes from the installed PROJ database. Coordinates use traditional GIS axis order (easting, northing); scale is projected, not constant geodesic scale. Area-of-use bounding boxes are necessary checks, not jurisdiction polygons. Source data completeness and accuracy remain those of the selected project.

## API

Root and project-scoped endpoints (`/api/projects/{slug}` prefix):

- GET `/exports/sheets/capabilities`
- POST `/exports/sheets/plan`: exact projection, projected bounds, map rectangle, native source zoom/work count, map metre dimensions, geographic datum, actual active render layer order and adaptation warning.
- POST `/exports/sheets`: original full-size PNG attachment, with pHYs DPI and iTXt Map sheet JSON metadata.

Example:
```json
{"template":"american","center":[37.64,54.2],"pixels":10000,"scale":24000,"dpi":300,"layers":["paper-background","water","buildings","major-roads","streams","places"],"title":"Тульская область","renderer":"cpu","order":"civil"}
```
Layer IDs are project-specific. Up to 96 selected IDs, at most 32 visible at the calculated source zoom. Optional priorities list corresponds to selected layer IDs; optional buffer applies shared label declutter. Default order is saved order. Explicit civil order groups known preset IDs: background and land tints → hydrography → remaining thematic objects → places/points; shared labels above. Other IDs retain relative order in the thematic group. No saved styles or projects modified.

## Rendering and limits

A square canvas 1000–10000 pixels per side, 96–600 DPI. Actual map rectangle retains one common projected metres/pixel = scale × 0.0254 / DPI. The American quad may not fit at requested scale/DPI: plan rejects rather than distort or fake its extent. Native Mercator source resolution is computed conservatively from local projection Jacobian over the map, never deliberately enlarged from an under-resolved tile zoom. All selected layers composed server-side once per native tile with shared labels. A disk-backed GDAL VRT and warp produce a projected TIFF; short Pillow strips draw real metric grid, geographic ticks, direct final-pixel text/frame/legend, and scale bar. PNG streamed from file; no full 100MP browser canvas or oversized WMS mosaic. Text on the collar is rasterized directly at final resolution, not vector text in PNG. Reprojected map glyphs use native adequate source resolution and bilinear sampling.

Single process-wide active sheet job, plus project export admission, maximum 4096 native tiles, 512MiB tile-file budget, 350MiB output, 1800 seconds; operator must provide disk space for temporary tiles, TIFF and final PNG. Files are created in a private temporary directory and removed when download closes or fails. Native renderer CPU/GPU selection is honored; reprojection/layout uses GDAL/Pillow CPU. No partial maps are silently returned. Cancelling the browser's request stops waiting, but an already-running bounded operation may finish before resources are released. Public read-only demo does not export sheets. Docker runtime installs system Python GDAL/Pillow; standalone installs must provide those modules and DejaVu fonts in standard system paths.

CI exercises the actual regional renderer and verifies PNG pixel dimensions, DPI, EPSG, common scale, source provenance, real nonempty map content and full-resolution crops. The full regional sheet smoke is selected by the validation branch or manual workflow dispatch to avoid repeating costly 100MP exports on unrelated commits. No Tula DEM is present unless independently supplied. Source attribution is printed and embedded in PNG; an absence of drawn features is not proof of their real-world absence.
