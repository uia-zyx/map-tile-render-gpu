# Local large DEM / Cloud Optimized GeoTIFF windows

A configured local COG can now supply a bounded area without uploading or
reading the entire raster into application memory. This is a separate operator
source workflow; the existing project DEM import remains 32 MiB/1M cells and
still validates every uploaded physical elevation sample.

## Configure a source

Place a **physical, single-band numeric GeoTIFF** with a valid CRS together
with a registry JSON in a directory controlled by the operator. Example:
 
```json
[
  {
    "id": "regional-dem",
    "title": "Regional DEM",
    "path": "regional-elevation.tif",
    "target_epsg": 32637,
    "units": "metres"
  }
]
```

Set MAP_DEM_CONFIG to the registry path. Mount the directory read-only into
the container and point MAP_DEM_CONFIG at that mounted file. Paths are relative
to the registry directory; URL, VRT, directory traversal and symlink escape
are not accepted. The explicit units="metres" opt-in permits a source up to
8 GiB; the operator must verify its real units and provenance. The source must
be numeric unscaled elevations, not a byte image. When larger than one million
cells it must have valid internal tiled blocks of 16..1024 pixels and a
monotonically smaller internal overview pyramid with a level <=1M cells.
No remote HTTP reads or external overview/PAM files are enabled.

To build such a COG from an already authorized numeric DEM, without altering
the source, e.g.:

```sh
gdal_translate -of COG -co COMPRESS=DEFLATE -co BLOCKSIZE=256 -co RESAMPLING=AVERAGE \
  elevation.tif elevation-window.cog.tif
```

Verify (by gdalinfo) CRS, units, NoData and internal overview sizes; do not
assign missing elevation units or vertical datum merely from a CRS name.
Vertical shift is disabled; the tool does not invent a vertical datum.

## Select a bounded area

GET /terrain/status shows window-enabled sources and server limits. For a
window request, pass an ordered WGS84 bounding box (west, south, east, north)
and metric pixel spacing (1..2000 m) in the configured source target UTM
neighborhood. The server does not silently increase resolution or downscale.

```sh
curl -X POST http://localhost:8080/terrain/derive \
  -H 'Content-Type: application/json' \
  -d '{"dem_id":"regional-dem","tool":"subset","bounds_wgs84":[37.6,54.1,37.65,54.15],"resolution_m":30}' \
  --output selected-dem.tif
```

The same window fields work with contours, hillshade, color_relief, slope,
aspect, TRI, spot heights and existing preview routes (hillshade/contours only).
`subset` returns a numeric georeferenced Float32 TIFF, with valid NoData
and an aligned UTM metric grid; use it in the existing project DEM import with
units=metres, then generate relief and contours and create the three-layer map.

The server creates a private GDAL warp VRT plan, checks the exact projected
dimensions and pixel spacing before reading samples, and uses GDAL AUTO internal
overview selection and a 64 MiB block cache + 64 MiB warp budget. The output
must be 3×3 through 1M cells, at most 32 MiB/60 seconds, and all selected
resampled valid samples must be terrestrial metre values. No entire source
statistics or decoded raster are loaded. The source file metadata is checked
before and after reading; do not mutate a registered source in place while
requests run. The responses are no-store; all NoData remains distinct from
valid elevation. Source-level values outside the selected resampled area
are not certified, and the original source is not modified.

The actual regression fixture is a synthetic 8192×8192 Int16 COG (about
179 MB) with five internal overview levels and a NoData hole. A fine AOI is
checked pixel-for-pixel against an independently cropped small reference,
coarse AOI source-window/overview use is inspected in direct GDAL debug
output, and the same selected data is checked through HTTP and actual server
composite XYZ/WMS. This is evidence for bounded **local** COG processing,
not a claim of remote HTTP range support, planet-wide datasets, actual Tula
relief, or seamless multi-source mosaic priority (separate future work).
