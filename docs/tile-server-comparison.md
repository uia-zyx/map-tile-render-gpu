# Cartographic example and interoperability audit

Official documentation used for comparison (reviewed for this release):
- [MapServer WMS server](https://mapserver.org/ogc/wms_server.html)
- [GeoServer WMS reference](https://docs.geoserver.org/stable/en/user/services/wms/reference.html)
- [Martin tile server and source catalogue](https://maplibre.org/martin/)
- [TileJSON 3.0 specification](https://github.com/mapbox/tilejson-spec/tree/master/3.0.0)
- [MapLibre hillshade style](https://maplibre.org/maplibre-style-spec/layers/#hillshade)
- [GDAL gdal_contour](https://gdal.org/en/stable/programs/gdal_contour.html)

| Area | This renderer | Reference / next steps |
|---|---|---|
| Raster XYZ | Native 256px PNG with CPU/GPU selection; per-project TileJSON | Martin also serves native MVT; this release does not add MVT |
| WMS | GetCapabilities, GetMap 1.1.1/1.3.0 | GeoServer / MapServer additionally support feature interrogation & graphic legends; GetFeatureInfo and GetLegendGraphic remain open |
| Legend | Structured effective server style at `/legend`; Studio live visibility, overrides and swatches | Not a WMS GetLegendGraphic or exhaustive point-symbol legend |
| Terrain | GDAL raster tiles; configurable transparent hillshade, independent contour overlays and indexed GeoJSON | MapLibre supports separate color and DEM lighting modes. Native terrain mesh / 3D camera not implemented |
| Contour derivation | Metric registered DSM, interval, offset, index classification, WGS84 GeoJSON | GDAL contour generation, operator bounded; no invented elevations |
| Styling | Geometry, generalization, labels, basic patterns, original point symbols | SLD/SE import, vendor-specific expression parity remain open |
| Other protocols | XYZ, WMS and ZIP | WMTS/TMS, OGC API Tiles, WFS, vector MVT output remain open |
| Caching | Bounded in-process tile PNG cache | Distributed seeding/cache invalidation across hosts remain open |

## Discovery API

`GET /tilejson/{id}` provides TileJSON 3.0: absolute XYZ URL, name, scheme,
zoom limits, optional configured view center, attribution. Raster extension
`format: png`, `tileSize: 256`. Bounds are omitted when not verified; a home view
is not a data extent. Unknown layer returns 404.

For local HTTP the allowed Host header is used after the request-policy check;
for TLS set `MAP_TILEJSON_ORIGIN=https://maps.example.org` together with the
existing allowed host/origin policy. Forwarded headers are not used. Configure an
origin only, not a path or query. Use the same origin for reverse-proxy access.

`GET /legend` returns JSON layer IDs, titles, configured visibility, opacity,
zoom limits, style, hillshade and available geometry metadata. Does not expose
source credentials. Browser legend reflects interactive overrides and zoom.
Both routes also work under `/api/projects/{slug}` within an activated project.

`POST /terrain/preview`: existing PNG hillshade response with extent; now also
accepts `{"dem_id":"regional-dem","tool":"contours","interval_m":20,"offset_m":0,"index_every":5}`.
The contour response is inline RFC7946 GeoJSON with `ELEV`, boolean `index`,
and `interval_m`; `/terrain/derive` returns identical attributes as an
attachment. Allowed index range 2–10. Neither edits the project nor source files.

The PDF reference of 1983 (1:200,000 and 1:500,000) informs color and line
hierarchy. These are original symbols applied to modern previous regional diagnostic data, not a
reproduction of a State mapping sheet or a certified scale.
