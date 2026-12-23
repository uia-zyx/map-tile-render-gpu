# Data provenance and licenses

This is real public civil geographic data for Monaco, not synthetic features.

## OpenStreetMap

- Pinned Geofabrik public extract, 22 December 2026:
  https://download.geofabrik.de/europe/monaco/monaco-261222.osm.pbf
- Publisher MD5: f22a1c5013a4410fa59973c0e74586e4, verified on download.
- SHA-256: b29a6e5d2cb63edbae32b7f75afe69f7f476f3efdc43c8f7cbf0a6d20cd66ebe.
- © OpenStreetMap contributors, Open Database License (ODbL) 1.0.
  https://www.openstreetmap.org/copyright and
  https://opendatacommons.org/licenses/odbl/1-0/
- Redistribution of the source extract and the transformed OSM database:
  ODbL 1.0. `monaco-coastline.geojson` is 23 actual coastline line features
  from that same pinned PBF, with only cartographic attributes. The importer transforms coordinate geometry and extracts a small subset
  of public cartographic tags; no separate private dataset is combined into OSM.
  Geofabrik's public extract omits contributor usernames, user IDs and changeset IDs.

## Copernicus WorldDEM-30 public DSM

- Copernicus DEM GLO-30 public 2021 release, opened via AWS Open Data registry
  on 23 December 2026:
  https://registry.opendata.aws/copernicus-dem/
- Original tile: Copernicus_DSM_COG_10_N43_00_E007_00_DEM.tif.
  https://copernicus-dem-30m.s3.amazonaws.com/Copernicus_DSM_COG_10_N43_00_E007_00_DEM/Copernicus_DSM_COG_10_N43_00_E007_00_DEM.tif
- Original: 3600 × 3600 Float32, EPSG:4326, SHA-256
  234bb778988bde3a554a45184b8328e67accd8187d2b8745a4c456d41edd6466.
- Local crop: 252 × 252 pixels on the original sample grid, requested
  7.39–7.46°E, 43.70–43.77°N; actual raster grid bounds in gdalinfo.
  Source value range approximately -1.02 to 1116.87 metres.
- These are surface-model elevations (including vegetation/buildings),
  not officially surveyed bare-earth or benchmark elevations.
  Derived local relief is GDAL color-relief, 20m positive contour lines and
  63 labelled maximum samples from 24×24 native pixel windows.
  `monaco-index-contours.geojson` is the 22-feature 100 m subset of those
  20 m contours (no interpolated or independently measured data).
- License: https://documentation.dataspace.copernicus.eu/APIs/SentinelHub/Data/DEM/resources/license/License-COPDEM-30.pdf
- Source and modified data notice and liability disclaimer in ATTRIBUTION.txt.
  The source provider, EU and ESA do not endorse this software or example.

SHA256SUMS records the shipped files. Keep this notice and ATTRIBUTION.txt with
derived data and maps, including publicly displayed XYZ/WMS/printed outputs.
