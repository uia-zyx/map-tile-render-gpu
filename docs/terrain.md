# DEM derivation (terrain panel)
This optional local-processing workflow accepts no client paths or uploads. Set
`MAP_DEM_CONFIG=/absolute/path/dem-registry.json` before starting the renderer.
The JSON is an array of up to 32 entries:

```json
[
  {"id":"regional-dem","title":"Regional DEM","path":"data/dem.tif","target_epsg":32632}
]
```

The registry directory is the allowed source root; paths must be relative,
canonical local GeoTIFF files under that directory. The operator certifies that
heights are unscaled **metres**, including when the band has no unit metadata.
The source must have a known horizontal CRS, one numeric band and 3×3 up to
1,000,000 cells. Non-metre units, scales/offsets and incompatible target UTM
neighborhoods are rejected. Only UTM EPSG:32601–32660/32701–32760 is accepted;
use the local zone (e.g. 32637 in Tula). The workflow bilinearly reprojects
to this metric CRS with the same bounded number of cells; vertical datum
conversions are disabled. The original source is not modified. Heights are
approximate DEM samples (not geodetic survey marks).

GET `/terrain/status` lists IDs/titles, tools and limits without paths.
POST `/terrain/derive` with JSON `{"dem_id":"regional-dem","tool":"contours",
"interval_m":10,"offset_m":0}` returns RFC7946 GeoJSON lines with ELEV in metres.
The contour interval is 1–1000 m; min step and crossing cap limit output.
`spots` returns RFC7946 points with ELEV, kind peak/pit and local_relief_m:
optional neighborhood radius (1–5 cells), minimum local relief from center to
window edge (0.1–1000 m), spacing in cells (1–100). The search compares the whole
window, skips NoData/outer cells, resolves equal candidates deterministically,
then greedily accepts by relief with a grid-based minimum separation. This is
a local DEM-extrema approximation, not GRASS morphometric analysis or a
watershed-based topographic prominence.

Raster operations `hillshade`, `slope`, `aspect`, `color_relief`, `tri` return
georeferenced GeoTIFF in the configured metric CRS. Slope/aspect are degrees,
TRI metres; color relief uses each DEM's height range with alpha for NoData.
The default GDAL neighborhood excludes edge/missing pixels. Source elevation
values must fall in the terrestrial range -12000..10000 m. The color ramp is
relative to the selected DEM and not an absolute inter-DEM legend.

The `/terrain/derive` response is a file download, **not an automatic layer registration**.
For hillshade, `POST /terrain/preview` accepts the same bounded request and returns
a transparent RGBA PNG with an `X-Map-Extent` JSON array
`[minX,minY,maxX,maxY]` in EPSG:3857 (outer pixel edges, not pixel centers).
The server calculates the shading in the registered local UTM CRS first and
reprojects only the shade raster; flat areas and NoData are transparent,
dark slopes add black shadow, light slopes add a subtle white highlight.
Combined and Igor styles provide shadow only. This is shaded-relief visualization,
not a ray-traced cast-shadow simulation or a 3D terrain mesh.
Both routes share the same processing semaphore and time/cell limits.

In the React studio choose **Рельеф → Отмывка рельефа → Показать рельеф на карте**.
The map moves to the result; adjust its intensity, move back to the DEM extent
or remove it. The temporary overlay survives switching inspector tabs, but
not a page reload or switching projects. It does not enter WMS, XYZ, ZIP or the
saved server project. Use the separate GeoTIFF download and registered layer
workflow for persistent publication. `preview_tools` in the status response
advertises availability, while `download_only` still describes the derive endpoint.

To render downloaded lines/spot heights, place the GeoJSON under the configured
data directory, register as a geojson layer and style labels with `field:ELEV`
and `suffix:" м"`. For derived GeoTIFF use a registered GDAL raster source.
No live map config is changed by a request.

Resource controls: one active terrain request, 60s timeout, 128 MiB source
file, 32 MiB work-grid/output file, 1M cell cap, 200k contour crossings,
20k spot points. Child stdout is read with a hard 1 MiB cap; overflowing
children are killed and reaped, and stderr is discarded without buffering.
Executables are fixed and invoked without shell, arguments
are bounded typed values or server-resolved paths; scratch files are temporary.
Run tests/terrain_smoke.py as documented in its header for real GDAL HTTP
coverage. GDAL runtime required (already in Docker image). For an actual previous regional diagnostic
map browser regression, build the React frontend and Rust server, then run
`python web/tests/terrain_preview_smoke.py` with Playwright/Chromium installed.

References: [gdal_contour](https://gdal.org/en/stable/programs/gdal_contour.html),
[gdaldem](https://gdal.org/en/stable/programs/gdaldem.html),
[GRASS r.param.scale](https://grass.osgeo.org/grass-stable/manuals/r.param.scale.html)
(conceptual background for neighborhood-dependent terrain classification).
