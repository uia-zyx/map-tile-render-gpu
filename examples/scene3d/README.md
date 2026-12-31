# Monaco · 3D tiles and synthetic satellite gallery

A fully separate demo from the regional PostGIS/Tegola example. **Real** public OSM footprints, roads, vegetation and coastline, plus Copernicus GLO-30 surface elevations. The same saved style works in 2D and the 3D experimental renderer; 3D-specific materials and mesh assets are optional extensions. No PostgreSQL, existing project, existing cache or remote renderer is used. **Output images are simulated renders, not satellite observations.**

## Docker (Windows / Linux)

Read the [Copernicus WorldDEM-30 licence](https://documentation.dataspace.copernicus.eu/APIs/SentinelHub/Data/DEM/resources/license/License-COPDEM-30.pdf), then from this directory run:

```sh
docker compose build
docker compose run --rm prepare --accept-dem-license
docker compose up -d renderer
```

Open <http://127.0.0.1:8087>. This uses a dedicated named volume and the current repository build, not a pulled production release. The prepare step is explicit and verifies SHA256. Re-running it reuses verified source bytes and regenerates only this example's generated files; it rejects mismatched input rather than overwriting it. Nothing is imported into your regional data store. No credentials are needed. To stop: `docker compose down` (retains data and the dedicated derived PNG cache; no user cache is accessed). The example cache is limited to 1024 MiB; set `MAP_DISK_TILE_CACHE_MODE=off` to disable it.

Create the 12-image gallery from the actual running server; it uses only native PNG tile responses, assembling them into mosaics with no external image manipulation except captions:

```sh
docker compose run --rm gallery
docker compose cp renderer:/app/projects/gallery ./gallery
```

The gallery contains individual PNGs, two comparison sheets, `gallery-metrics.json` (per-tile render time, backend, cache, terrain, checksums), and the complete source attribution in `ATTRIBUTION.txt`. It exits nonzero when a requested scene fails rather than silently presenting a partial set as successful. The default 2×2 tiles make a 512×512 scene; `docker compose run --rm gallery --span 4` makes 1024×1024 and takes longer. Use `--variants 01-3d-day,07-pan` to limit work. The server must report real DEM and the selected synthetic sensor mode; flat or unverified tiles are rejected.

Set `MAP_OBLIQUE_BACKEND=cpu` to force the CPU reference backend, or use `auto` (default). `wgpu` is available only if the container actually has a compatible device; this portable Compose file does **not** configure physical NVIDIA/AMD/Intel passthrough. For hardware rendering, use the appropriate host runtime and explicit device configuration documented by RustMap. `MAP_SCENE_PORT` changes only the host port. No claim is made that this demo exercises physical GPU hardware by default.

## Local (one command with existing build)

Requires Python with GDAL bindings and GDAL CLI (`ogr2ogr`), plus Pillow for the gallery. The Rust executable must include the experimental 3D API. From this directory:

```sh
python run.py --binary /path/to/map-tile-render-gpu --accept-dem-license
```

On Windows pass the full `.exe` path and use a Python environment that imports `osgeo`. On Debian/Ubuntu, `/usr/bin/python3` with `python3-gdal gdal-bin python3-pil` works. In a separate shell:

```sh
python gallery.py http://127.0.0.1:8087 gallery
```

The launcher uses `work/` by default, strips inherited `MAP_*` overrides so it cannot attach to your existing application store, and binds only loopback. `--port` sets a different port; `--work` must be a dedicated empty/new directory or a previously initialized demo directory. `--backend cpu` explicitly selects the reference renderer. `--cache off` disables the isolated derived PNG disk cache. `--pbf` and `--dem` accept exact pinned local inputs for offline preparation. The pinned Geofabrik download may cease to be published in future: keep the original file locally; silently substituting latest would not reproduce this fixture.

## Provenance and visual limitations

- Geofabrik [Monaco data](https://download.geofabrik.de/europe/monaco/), pinned 2026-12-30 PBF; publisher MD5 independently verified during fixture preparation. SHA256 is checked by the script. 1,621 building footprints, 667 OSM-mapped trees, 449 major roads, 732 minor roads, 2,231 paths, 15 forest and 179 park polygons. 52 buildings supply an explicit height, 461 supply number of floors, and 1,108 have no height/floor information and use the explicit estimated fallback. These are counts of source features, not independently surveyed object inventories. Trees/grass and lamp mesh appearances are illustrated by built-in CC0 library assets; scatter locations are simulated and not observed vegetation positions. Source tags are retained only as needed for style/geometry.
- Copernicus public [GLO-30](https://copernicus-dem-30m.s3.amazonaws.com/readme.html), the N43 E007 tile. Native WGS84 grid cropped without resampling to approximately 7.403–7.455°E, 43.720–43.761°N. The numeric elevations use EGM2008 metres. This is a DSM, including buildings/vegetation, **not** a centimetre-scale bare-earth DEM; fine surface texture does not add actual geographic information.
- The ocean and land background are derived by polygonizing the actual OSM coastline within a declared small bounding rectangle; no coastline was extrapolated. Render inside the covered region; neighboring France is not completely represented by this tiny extract.
- Geometry is parsed with GDAL OSM/GEOS; generated GeoJSONs, config, DEM registry and SHA256 manifest are under `work/` or the Compose volume and are not committed. Styled controls include PBR water/vegetation/ground/masonry/asphalt, terrain, an illustrative night/day scene, monochrome and color optics, pixel art, haze, blur and noise. The synthetic GSD values control the visual filter, not actual spatial resolution of source observations. No actual traffic position or satellite sensor data is represented.

## Required attribution

© OpenStreetMap contributors (ODbL 1.0), <https://www.openstreetmap.org/copyright>.

Produced using Copernicus WorldDEM-30 © DLR e.V. 2010-2014 and © Airbus Defence and Space GmbH 2014-2018 provided under COPERNICUS by the European Union and ESA; all rights reserved.

The organisations in charge of the Copernicus programme by law or by delegation do not incur any liability for any use of the Copernicus WorldDEM-30.

No affiliation or endorsement implied. Keep this notice with distributed output. Built-in mesh/texture asset licences are retained by their respective engine asset catalogues.
