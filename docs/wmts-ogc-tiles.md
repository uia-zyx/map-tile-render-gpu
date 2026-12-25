# WMTS 1.0.0 and map tile discovery

The server exposes saved, visible map layers using the existing native 256×256 EPSG:3857 PNG tile renderer, including data sources, typed filters, styles and scale visibility. This is read-only portrayal; no feature attributes or geometry downloads, no SQL and no style overrides. It does not publish invisible/zero-opacity layers or levels outside layer zoom and scale ranges.

## QGIS WMTS

In QGIS, create a **WMS/WMTS** connection using `http://localhost:8080/wmts`. For a saved project use `http://localhost:8080/api/projects/<slug>/wmts`. Select a published layer, PNG and `WebMercatorQuad` (EPSG:3857).

- GetCapabilities: `/wmts?SERVICE=WMTS&REQUEST=GetCapabilities&VERSION=1.0.0`
- GetTile: `/wmts?SERVICE=WMTS&REQUEST=GetTile&VERSION=1.0.0&LAYER=<id>&STYLE=default&FORMAT=image%2Fpng&TILEMATRIXSET=WebMercatorQuad&TILEMATRIX=4&TILEROW=5&TILECOL=9`
- Same project-specific KVP requests: prefix `/api/projects/<slug>`.

Some clients (including GDAL WMTS) default to the highest global matrix rather than reading the layer's highest allowed limit. Select a supported zoom explicitly, for example GDAL connection option `tilematrix=2` for a layer whose upper limit is 2. Out-of-limit requests are rejected as specified.

Rows increase down and columns right, using the exact same integer indices as XYZ (`row=y`, `column=x`). The 23 matrix levels (0–22), 256-pixel tiles, true Web Mercator world extent, nominal 0.28 mm pixel scale denominator, top-left corner and per-layer matrix limits are exposed in XML. A layer's actual data bounds may be unknown and are not fabricated. Unknown layers/styles/formats/matrices or out-of-range tile indices return OWS ExceptionReport XML, not placeholder PNGs. Only `default` means the currently saved style. Each response is the exact layer XYZ tile, not a blended composite: composition opacity/blend are handled in composite map requests.

For HTTPS behind a trusted reverse proxy set `MAP_TILEJSON_ORIGIN=https://your-host` and preserve the configured Host. Advertised absolute service links use the same validated origin policy as TileJSON and do not trust unverified forwarding headers.

## OGC API Tiles map discovery (subset)

JSON endpoints expose map tile discovery and PNGs only:
- `/ogc` landing
- `/ogc/collections`, `/ogc/collections/<id>`
- `/ogc/tileMatrixSets`, `/ogc/tileMatrixSets/WebMercatorQuad`
- `/ogc/collections/<id>/map/tiles`, `/ogc/collections/<id>/map/tiles/WebMercatorQuad`
- `/ogc/collections/<id>/map/tiles/WebMercatorQuad/<matrix>/<row>/<col>` PNG

Prefix any route with `/api/projects/<slug>` for that saved project. Advertised links follow the same project scope. This is a practical read-only subset of the OGC API Tiles map discovery model, not an asserted OGC conformance certification. Full OGC API Common/OpenAPI/conformance and vector tileset classes are not claimed. WFS and OGC API Features must be separate, operator-approved feature publication; this release does not expose source attributes or geometry.

The public sample viewer retains its narrow XYZ-only protocol boundary. No database reimport, schema migration or new renderer required. For existing running local deployments rebuild the renderer only.

References: [WMTS 1.0.0 standard](https://www.ogc.org/standard/wmts/), [OGC API Tiles](https://ogcapi.ogc.org/tiles/), [Two Dimensional Tile Matrix Set](https://docs.ogc.org/is/17-083r4/17-083r4.html).

Actual regression `tests/wmts_http_smoke.py` exercises XML parsing, native matrix geometry and limits, invalid request OWS errors, same-source PNG byte equality, scope isolation and real GDAL WMTS client discovery/transfer. The same smoke also runs with the disposable indexed read-only PostGIS fixture and proves nonempty z4 WMTS/OGC/XYZ byte parity in root and two saved projects. It does not claim independent QGIS GUI or GPU hardware certification.
