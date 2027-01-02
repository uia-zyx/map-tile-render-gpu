# Regional 3D tiles · real OSM + DEM · synthetic satellite gallery

Готовый независимый пример RustMap: любой компактный региональный OSM PBF, реальный Copernicus GLO-30 DSM для той же области, единый 2D/3D стиль, 3D-ассеты, галерея оптических эффектов. **Это синтетический рендер, а не наблюдение со спутника.** Existing project, cache and PostgreSQL are not touched.

## Быстрый запуск Docker Desktop / WSL2 (одна команда)

Из каталога `examples/scene3d`, после ознакомления с [лицензией Copernicus](https://documentation.dataspace.copernicus.eu/APIs/SentinelHub/Data/DEM/resources/license/License-COPDEM-30.pdf):

```powershell
python run.py --docker --accept-dem-license --backend auto
```

Свой локальный PBF, без копирования в репозиторий; подготовка, проверка и запуск выполняются одной командой:

```powershell
python run.py --docker --accept-dem-license --pbf "D:\GIS\region.osm.pbf" --compose-project rustmap-my-region --backend auto
```

Для NVIDIA с поддержкой графического passthrough используйте `--backend auto --nvidia-auto` (автоматический fallback внутри успешно запущенного контейнера), либо `--backend gpu --gpu-vendor nvidia` (строгий физический Vulkan, без CPU/llvmpipe). CPU: `--backend cpu`. Добавьте `--gallery` для автоматического построения полной галереи после подтверждения нативной 3D готовности, например `--gallery-zoom 19 --gallery-variants 13-mono,14-pan-070,15-pan-143`. Ничего дополнительно скачивать для текстур и 3D-моделей не требуется: проверенные карты материалов и модели CC0 уже встроены в движок. Для повторного запуска того же подготовленного примера допускается `--skip-build`; старый renderer должен быть остановлен, чтобы не изменять используемый им набор данных.

В браузере готовый проект <http://127.0.0.1:8087/?project=scene-aerial>. `--port` меняет порт. Отдельный `--compose-project` создаёт собственный именованный volume для другого региона. Остановка `docker compose -p rustmap-my-region down` сохраняет данные и отредактированные проекты; скрипт никогда не удаляет volumes. Если Docker Desktop предоставляет только CUDA compute, это **не** доказательство Vulkan, а строгий режим честно сообщит об ошибке.

## Six main photographic profiles; legacy projects remain editable

The main 3D toolbar shows six synthetic photo recipes: Spring, Summer, Autumn, Winter, Day monochrome and Night monochrome. They share the neutral `scene-aerial` material style, identical physical source geometry and nadir camera. In PNG the four seasonal views use restrained 0.7 m/pixel target optical settings; day/night monochrome use the panchromatic simulation. Actual ground resolution is limited by the source data and tile sampling, and is reported separately. Live 3D offers the four seasons, retaining its supported lighting and weather without pretending to apply PNG optics. Complete-source synthetic PNG scenes use world-aligned class-specific ground reflectance (including farmland, orchards and vineyards) and seasonal albedo for vegetation and roofs. Winter is illustrative snow coverage, not observed snowfall; explicit broadleaf and evergreen crowns, grass blades and roofs retain separate seasonal semantics. Water, asphalt, woody trunks and unknown walls retain their original material. Live 3D consumes the same classified surface metadata while preserving model and camera during seasonal changes. The default opens Aerial/Summer; manually choosing other projects and custom settings is still supported. Selecting a camera recipe never changes a saved project or its sources. The default gallery renders only these six; previous 81 camera experiment IDs remain in the catalog and may be explicitly requested with `--gallery-variants`. Previous gallery PNGs and user-saved projects are not deleted.

The first successful launch provisions sixteen **actual editable RustMap projects** using the server’s existing revision-checked project API, sharing the same configured source files without copies: Natural, Aerial, Cartographic, Night, Terrain, Mineral, Slate, Silver, Alpine, Spring, Autumn, Frost, Arid, Coast, Urban and Ruby vegetation. Each contains ordered layer groups (surfaces, networks, structures, vegetation/props, optional imagery), reusable universal 2D/3D style definitions and a project-local palette. The normal project selector shows only Aerial by default among the bundled 3D palettes. Expand “Show previous 3D examples” to reach the other palettes, or use `/?project=scene-aerial` etc. `--project-style scene-mineral` selects the suggested navigation URL and optional native gallery project. Existing projects are preserved even if the preset changes later; no auto-overwrite of operator edits. The canonical standalone GeoJSON configuration explicitly opts its physical land, water, vegetation, building and road layers into original-source 3D geometry at every zoom; illustrative extra park/traffic assets retain their authored LOD gates. All sixteen palettes preserve the same source membership, order, filters, visibility, geometry and asset settings. Physical paths/roads may still be subpixel at distant scales; source presence does not imply each road is separately resolved in an optical image. Roof-displacement and hybrid roof-imagery camera comparisons remain explicit opt-in experiments. Fresh example preparation updates the generated config checksum, but saved operator projects are never rewritten. Copy or save your own variants normally in the editor.


### Material palette design references

The 11 additional original palettes are available in the normal regional example as editable projects; they use exactly the same imported geometry and existing assets. They are **not** copies of commercial basemaps or scientific satellite products. Camera recipes 70–81 are opt-in for gallery rendering, so extending the catalog does not warm more tiles at boot. Select the recommended project for material colors, then apply its camera recipe separately. Texturing, model colors and 2D expression-driven paint can vary from the palette; the Silver PNG recipe uses the existing panchromatic camera for full-image monochrome. No style adds survey elevations or bathymetry. `81-night-deep-grain` is a distinct optional dark optical sensor recipe; it does not invent observations of illuminated windows or traffic. The normal regional synthetic scenes add **illustrative** road-aligned vehicle models from z15 (5 per km by default, optionally 0–30 in road appearance), seeded from the existing complete road geometry; no traffic data, routing or vehicle occupancy is queried. Vehicles are bounded decoration, omit mapped bridges/tunnels and explicitly restricted roads, and do not alter 2D cartography or source geometry. Complete-road/sample identity is stable across overlapping tile halos; distinct roads can produce adjacent illustrative models near intersections (these are not simulated traffic). If the decorative per-layer budget is reached, the tile is marked reduced-decoration rather than reducing source geometry; no unlimited or pixel-identical crowd distribution is claimed in this fallback. The separate mapped-streetlights leaf uses only the authorized OSM `street_lamp` category; lamp shapes and operating/emissive state are synthetic, not observed. It respects the configured minimum source zoom or z17 when source-range editing is enabled. Existing saved user projects are not overwritten; only exact unchanged stock drafts can upgrade automatically. Ruby is an illustrative mapped vegetation-class palette, not observed near-infrared reflectance, NDVI or plant health.

Design research: [CARTO basemap design](https://docs.carto.com/carto-user-manual/maps/basemaps) (light/dark figure-ground hierarchy), [swisstopo map content](https://www.swisstopo.admin.ch/en/map-content) (relief readability), [USGS topographic representation](https://www.usgs.gov/centers/cegis/science/cartographic-representation) (distinct water, vegetation, building and road categories), and [NASA false-color image interpretation](https://science.nasa.gov/earth/earth-observatory/how-to-interpret-a-false-color-satellite-image/) (the distinction between styling and actual band measurements). All colors were independently authored; no external tiles, services, fonts, or style files are required.

Camera/sensor/weather presets are a separate reproducible catalog (`gallery/presets.json`, tracked definitions `scene_presets.json`); the native project schema does not claim to save camera/sensor parameters. The 81 archived recipes include RGB/pan resolutions, clean grayscale, day/night, bright high sun, dawn, sunset, cloud/fog/snow/rain, four procedural cloud types, geometry-visible fog shafts, close-up synthetic roof displacement, seasons, dedicated Live 3D controls, optional licensed imagery and explicit CPU ray tracing. The camera catalog recommends a material style; applying camera settings need not change the active project. Unsupported runtime options are capability-gated. Live presets never contain PNG-only optical sensor/raytrace settings; shared presets use the implemented Live subset. The default fast renderer stays raster/PBR.

The native launch stores projects under `work/projects`; Compose persists projects in a distinct `scene-projects` volume (`/app/projects`), source/DEM/gallery volume mounted read-only in renderer as `/scene-data`, and derived PNG cache separately. Source data is never copied into each project. On region changes use another `--work` or Compose project name. Native local and internal Docker API host names are explicit, not wildcard-exposed.

## Start with your own PBF

Read the [Copernicus WorldDEM-30 licence](https://documentation.dataspace.copernicus.eu/APIs/SentinelHub/Data/DEM/resources/license/License-COPDEM-30.pdf), then run from this directory (Python with `osgeo`, GDAL command-line `ogr2ogr`, Pillow; RustMap executable from current integrated build):

```sh
python run.py --binary /path/to/map-tile-render-gpu --pbf /path/to/your-region.osm.pbf --accept-dem-license
```

Open <http://127.0.0.1:8087/?project=scene-aerial>. This one command validates the PBF, derives the default extent from its OSMHeader (GDAL feature extent only when header absent), computes the intersecting Copernicus degree tiles, downloads and verifies the bounded DEM inputs, builds the physical GeoTIFF mosaic, and loads the generated style and terrain registry. The terrain is automatically matched to **the selected PBF bounds**, not a separately hard-coded region. On Windows choose the GDAL-capable Python environment and full `.exe` path. `--port` chooses a different loopback port. `--backend cpu` selects CPU; `auto` selects a real supported WGPU backend or CPU fallback. `--cache off|write|read-write` controls only the generated PNG cache.

For an explicit public online OSM source, pass e.g.:

```sh
python run.py --binary /path/to/map-tile-render-gpu --pbf-url https://download.geofabrik.de/europe/monaco-latest.osm.pbf --accept-dem-license --work work-monaco
```

Only explicit HTTPS Geofabrik `.osm.pbf` URLs and redirects within that host are allowed. Other source providers can be downloaded by the operator and passed as local files. Optionally add `--pbf-sha256` for a known independent checksum. Without it the downloaded bytes are hashed and recorded, but not represented as a publisher-signed check.

Without `--pbf` or `--pbf-url`, the reproducible default uses the pinned [Geofabrik Monaco](https://download.geofabrik.de/europe/monaco/) archive `monaco-261230.osm.pbf`. Monaco's full declared extent includes part of the sea; the gallery has a curated city/harbor camera. If the dated file expires, retain the original local PBF or explicitly choose a current public URL with a new work directory. Do not silently substitute bytes while reproducing a pinned sample.

### Large regions and offline use

The PBF demo is deliberately bounded (128 MiB source, 250,000 renderable features, 16 intersecting 1° DEM tiles, 64 MiB per tile, 512 MiB total, and ≤1 million output DEM cells). For huge regions use the separate `examples/import` PostGIS workflow, or select a smaller extent inside the PBF header:

```sh
python run.py --binary /path/to/map-tile-render-gpu --pbf /path/to/region.osm.pbf --bbox 7.419 43.730 7.437 43.746 --work work-subset --accept-dem-license
```

The bbox syntax is **west south east north**, WGS84. The bounds above are an example in Monaco; choose your own region. A fresh `--work` must be empty; already prepared sources are immutable and verified on every rerun. Changing region or bbox requires a fresh work directory; no existing data is deleted. Antimeridian regions must be split explicitly. The automatic DEM mosaic uses native nominal 30m sample spacing for small regions and coarsens only when required by the bounded grid budget; actual grid spacing, valid-cell fraction, bounds, source hashes and elevation range are recorded in `manifest.json`. Geographic gaps or unavailable tiles are not invented. At coarse XYZ zooms, a small registered DEM may contribute no complete measured facet. The automatic flat preview still renders original authorized optical source structures, mapped roads and vegetation above an explicitly unmeasured flat datum; measured terrain, georeferenced imagery draping and measured-terrain roof-relief claims remain unavailable. Ordinary cartographic layers retain their conservative flat-preview behavior. A physical road narrower than the effective ground pixel size is not artificially widened; some roads are below the optical resolving limit. `--dem-dir` reuses matching Copernicus filenames from a local directory with no DEM network access; `--dem` is a convenience option for exactly one matching tile. Offline reruns reuse checksummed cached source files automatically. Optional `--sea-seed lon lat` identifies a known sea polygon only when the actual OSM coastline partitions the chosen bbox; incomplete coastline is never extrapolated and generic terrain background is not inferred land use.

## Docker (Windows / Linux)

```sh
docker compose build
docker compose run --rm prepare --accept-dem-license
docker compose up -d renderer
docker compose run --rm provision
```

For a custom PBF put it in `inputs/your-region.osm.pbf` (ignored by Git), then prepare with:

```sh
docker compose run --rm prepare --pbf /example/inputs/your-region.osm.pbf --accept-dem-license
```

This volume is dedicated to the regional scene example. To choose another region without modifying the initialized named volume, use a different Compose project name (`docker compose -p rustmap-scene-other ...` consistently), or separate local `--work`. `docker compose down` stops services without deleting data. The example uses an actual current source build, not a pulled production release. The portable Compose does **not** require a physical graphics device; the strict optional NVIDIA override is documented below.

## Gallery: actual PNG output, all images in one place

With the local renderer running:

```sh
python gallery.py http://127.0.0.1:8087 work/gallery --manifest work/manifest.json --zoom 18 --project-style scene-natural
python gallery.py http://127.0.0.1:8087 work/gallery --manifest work/manifest.json --zoom 19 --project-style scene-aerial --variants 13-mono,14-pan-070,15-pan-143,16-pan-blur,17-pan-motion,18-pan-vibration,19-pan-noise,20-pan-combined
```

Or with Compose:

```sh
docker compose run --rm gallery --zoom 18
docker compose run --rm gallery --zoom 19 --project-style scene-aerial --variants 13-mono,14-pan-070,15-pan-143,16-pan-blur,17-pan-motion,18-pan-vibration,19-pan-noise,20-pan-combined
docker compose cp renderer:/scene-data/gallery ./gallery
```

The native tile requests produce individual 512×512 images (2×2 tiles), comparison sheets, `gallery-metrics.json`, `ATTRIBUTION.txt`, and the local `catalog.json`. Add `--span 4` for 1024×1024, or `--lon`/`--lat` for a different camera within the prepared bounds. Each comparison uses the same camera and XYZ tile coordinates, and the same zoom. The default regional camera is chosen from usable PBF geometry, with a known Monaco city/harbor view when applicable. Optional z18/z19, different cameras, spans, saved project revisions, materials or backend versions get unique reproducible IDs and PNG filenames; the catalog retains them rather than overwriting another view. Variant selection IDs (e.g. `13-mono`) remain stable, `params.zoom` and `params.comparison` remain compatible. The latest `gallery-metrics.json` plus `gallery-metrics-<run>.json` preserve per-run measurements. On large regions choose a meaningful detailed view; near geographic dataset edges some tile pixels may be outside the coverage, so inspect the declared bounds.

The base variants include day/night, relief, optical color, pixel art, pure unfiltered grayscale (`mono`), panchromatic (`pan`) without effects at 0.7 m/pixel (70 cm/px), 0.7 pixels/metre (rounded 143 cm/px) and 1 m/pixel, plus isolated blur, directional motion, vibration-style motion + defocus, photon noise and combined effects. Source resolution is not improved by fine simulated GSD; neither noise nor blur claims to reproduce a particular real spacecraft. The gallery requires current native sensor capability and real DEM headers, records the saved project revision and actual native renderer; validates every PNG, records SHA256/backend/cache/terrain/timing, and exits nonzero if any requested native render fails. Explicit unsupported presets fail before rendering; default sets report skipped capability-dependent variants. Optional hybrid presets are skipped in a default gallery when a small photo does not cover the chosen mosaic, while synthetic variants still render. Explicit hybrid requests require the prepared imagery footprint, or opt in to documented partial coverage. Flat-vector preview or an incorrectly classified DEM is never accepted as measured terrain. Contact sheets caption and assemble actual native PNGs only; no image synthesis outside the renderer.

**Coarse optical ground coverage:** Complete-source, flat, nadir CPU reference PNG (zoom 0–13, explicit high AA, day/night, no DEM or georeferenced imagery/geometry lighting) can resolve thin constant-color ground triangles using exact fractional pixel area in linear light rather than relying solely on one/four sample locations. Physical widths and source geometry remain unchanged; overlapping same-plane faces are composited by the established layer/color order without double-counting. Pixels touching a potentially occluding elevated, shadow, textured, canopy or leaf face, or exceeding local complexity limits keep the existing raster samples. A global work-budget exceedance discards the entire analytic pass. Fresh responses report candidate resolution/fallback counts and exhaustion; cache responses report the coverage policy, not unavailable per-render counters. This is not a guarantee of road visibility through buildings/vegetation or a feature-complete optical measurement, and does not change automatic/performance AA, DEM, tilted, PBR, raytraced, Live 3D or ordinary 2D modes.

**Opt-in CPU ray tracing:**

```sh
python run.py --backend cpu --accept-dem-license --gallery --gallery-variants 46-ray-day,48-ray-pan-070
# Or on an already running example:
python gallery.py http://127.0.0.1:8087 work/gallery --manifest work/manifest.json --project-style scene-natural --zoom 18 --variants 46-ray-day,47-ray-night
```

Variants `46-ray-day`, `47-ray-night`, `48-ray-pan-070`, `55-ray-hybrid`, `56-ray-cloud`, `57-ray-fog`, `58-ray-dawn`, `59-ray-sunset`, `64-ray-fog-shafts-day`, `65-ray-fog-shafts-dawn` are explicitly experimental PNG-only CPU BVH (PBR hits, sampled sunlight shadows, one rough reflection and hit-aware cloud/fog volume). They require native capability `raytrace.available` and the real CPU BVH response headers; no silent raster substitution. Default gallery excludes them; opt in supported general-purpose BVH variants via `--gallery-include-raytrace` (standalone gallery `--include-raytrace`). `69-ray-roof-relief-20` is a separate explicit close-up request. Strict GPU mode rejects CPU tracing. This is not hardware RTX, complete multi-bounce GI/path tracing, or a Live 3D effect; raster is faster and remains default.

### Four cloud profiles, geometry-visible fog shafts and roof close-up

These are additional specialized comparisons, not hidden replacements for the fast standard gallery. The camera catalog exposes four procedural profiles: `60-cloud-cumulus`, `61-cloud-stratus`, `62-cloud-cirrus`, `63-cloud-cumulonimbus`. Select explicitly in PNG or from the editor when advertised. Overview z11 is recommended for a broad region that actually covers the mosaic:

```sh
python gallery.py http://127.0.0.1:8087 work/gallery --manifest work/manifest.json --project-style scene-natural --zoom 11 --variants 60-cloud-cumulus,61-cloud-stratus,62-cloud-cirrus,63-cloud-cumulonimbus
```

A small Monaco fixture cannot fill a 2×2 overview at z11. Omit `--zoom` to use the recommended overview only if it fits the prepared extent; otherwise the gallery selects its regional zoom and explains why. If z11 is explicitly requested outside coverage, the gallery rejects it before rendering. The prepared profile is verified using `weather.cloud_types` and the response `X-Map-3D-Cloud-Type`; this is the selected **synthetic procedural type**, not observed meteorology. The four profiles are explicit gallery comparisons rather than mandatory default workload.

Geometry-visible fog shafts use additional CPU BVH sunlight-visibility queries at volume samples, supported only when the runtime advertises `raytrace.volume_atmosphere=hit_depth_cloud_fog_cpu_geometry_visibility`:

```sh
python gallery.py http://127.0.0.1:8087 work/gallery --manifest work/manifest.json --project-style scene-natural --zoom 18 --variants 64-ray-fog-shafts-day,65-ray-fog-shafts-dawn
```

Optional true **synthetic roof geometry relief** is a separate, bounded feature at z19–22 for source-height roofs, not merely a normal map. Compare identical camera and lighting with `66-roof-relief-reference` (0 cm), `67-roof-relief-20`, `68-roof-relief-30`; use `69-ray-roof-relief-20` for a distinct CPU BVH experiment. For the Monaco fixture an actual height-tagged building is near 7.4317756°E, 43.7409433°N (OSM `height=62`); this is a suggested source location, **not a promise that a render will contain eligible roof triangles**:

```sh
python gallery.py http://127.0.0.1:8087 work/gallery --manifest work/manifest.json --project-style scene-natural --zoom 19 --lon 7.4317756 --lat 43.7409433 --variants 66-roof-relief-reference,67-roof-relief-20,68-roof-relief-30
```

For one-command launch pass `--gallery --gallery-zoom 19 --gallery-lon 7.4317756 --gallery-lat 43.7409433 --gallery-variants 66-roof-relief-reference,67-roof-relief-20`. The gallery automatically recommends z19 for these explicitly selected variants when no zoom is given. It checks declared geometry-relief amplitude and zoom ranges, the native `X-Map-3D-Geometry-Relief` requested-cm and fresh source-face/added-triangle counts. It refuses to present a freshly rendered zero-eligible-roof comparison as changed geometry. Cached responses can omit count metadata, in which case the image is labelled “cached mesh counts unavailable,” never fabricated as a confirmed changed mesh. Counts are per native response and can overlap across halos/metatiles, so the manifest records maximum reported counts, not a fictional unique total. The relief is procedural height-map geometry pinned along roof edges and is **not surveyed roof detail**. Opt-in comparisons preserve the baseline raster and avoid accidental expensive work during ordinary startup.

**Editor integration contract:** The launcher and Compose set `MAP_SCENE_GALLERY_DIR` to the prepared gallery folder. The generated `catalog.json` version 1 includes `synthetic:true`, source SHA256, bbox, attribution, and items with ID, title, relative PNG basename, dimensions, SHA256, renderer backend, terrain, render parameters, and availability. The editor's gallery handler may expose only validated `catalog.json`, `presets.json` and matching basename PNGs from this configured local directory, not arbitrary filesystem paths. Preset item IDs remain stable; metadata includes localized titles, recommended project style, applicable PNG/Live mode, imagery availability, experimental flag, and canonical native query parameters, plus recommended zoom and opt-in/required capability metadata for specialized comparisons. Gallery project file `projects.json` reports provisioning state/revision locally. Generated images and input data are excluded from Git; the reproducible example directory itself is tracked. Re-running at another zoom adds those outputs; a catalog belonging to another region is refused rather than mixed.

### Mapped ground appearance
Complete-source optical scenes retain exact mapped grass/meadow, scrub/heath/shrubbery, sand/beach and bare-rock/scree polygons and shade them with distinct continuous, footprint-filtered synthetic reflectance. The original source colors remain editable; world-aligned variation uses no new surveyed data, inferred ravines, dune elevations, tree locations or vegetation indices. An explicitly mapped non-forest ground polygon (notably scrub/heath) in a ForestMix layer keeps its surface rather than being populated with illustrative full-height forest trees. Ordinary 2D and manually selected non-complete-source styles remain unchanged. CPU, GPU and ray reference shaders share the same ground category function; Live GLB embeds a bounded, guttered synthetic texture for mapped surfaces. The supplied DEM still provides terrain geometry; georeferenced imagery retains its existing precedence.

## Provenance and visual limitations

- OSM Geofabrik extract or operator-selected **current** regional OSM PBF. The default Monaco PBF SHA256 is checked; its publisher MD5 was independently verified when creating this example. Default actual source counts: 1,683 building-layer polygon features (1,620 non-part features and 63 valid tagged building parts; 82 explicit height, 485 levels only, 1,116 estimated fallback), 667 mapped trees, 449 major roads, 732 minor roads, 2,231 paths, 15 forest + 179 park polygons. These are source geometry features rather than unique surveyed physical buildings. Valid tagged closed building-part ways are imported via a private copy of GDAL OSM configuration (no global change); `building:part`, `min_height`, `building:min_level`, and roof height/orientation/direction/levels tags are retained if present. No open or invalid part is converted into an invented polygon. Other regions obtain their own measured counts in the manifest. Trees/grass and lamp mesh appearances are illustrated by built-in CC0 library assets; scatter locations are simulated, not observed tree positions.
- Copernicus public [GLO-30](https://copernicus-dem-30m.s3.amazonaws.com/readme.html), WGS84/EGM2008 numeric metres. This is a DSM, including buildings/vegetation, **not** a bare-earth DTM or a centimetre-scale elevation survey. The fixture explicitly declares `surface_kind=dsm`, `allow_approximate_grounding=true`, and `vertical_datum=EGM2008`. Native responses must report `approximate-dsm`: coarse DSM is used as an illustrative base while 3D features may be raised again, so local feature heights may be overstated. For surveyed bare-earth grounding use a declared DTM; the example does not relabel or reconstruct one. Fine texture does not add actual geographic information. Default DEM path is selected by PBF bounds; public availability and licence still apply. The actual source SHA256 is recorded for every tile and checked on cache reuse. Exact Monaco DEM SHA256 is pinned. No invented heights.
- Generated OSM features and published source attributes are limited to geometry/style keys. Optional coastline-derived sea uses actual OSM coastline and a declared known sea point; it is not guessed for other regions. PBR materials/meshes and synthetic sensor effects are artistic render capabilities; a CPU fallback does not claim physical GPU PBR. The bundled engine registry selects verified Poly Haven photoscan maps (grass, forest floor, roof tiles, asphalt, concrete/facade; channels include diffuse, normal, roughness, height, AO where present), Kenney CC0 mesh models, and Poly Haven leaf diffuse/alpha cutout atlas. `manifest.json` records canonical repository asset SHA256, source/licence, selected material roles and verified file bytes. These are ready built-in illustrative assets, not mapped geographic texture observations. Runtime capability/header remains authoritative for GPU features; a different standalone binary is not certified by the checkout audit.

## Required attribution

© OpenStreetMap contributors (ODbL 1.0), <https://www.openstreetmap.org/copyright>.

Produced using Copernicus WorldDEM-30 © DLR e.V. 2010-2014 and © Airbus Defence and Space GmbH 2014-2018 provided under COPERNICUS by the European Union and ESA; all rights reserved.

The organisations in charge of the Copernicus programme by law or by delegation do not incur any liability for any use of the Copernicus WorldDEM-30.

No affiliation or endorsement implied. Keep this notice with distributed output. Built-in mesh/texture asset licences are retained by their respective engine asset catalogues.

## GPU / NVIDIA on Docker Desktop WSL2

Default `compose.yml` leaves 3D on automatic selection. To force the independent CPU fallback:

```sh
docker compose -f compose.yml -f compose.cpu.yml up -d renderer
```

For **strict physical NVIDIA Vulkan/PBR** (not CUDA raster and never software GPU), on a host with actual graphics passthrough enabled:

```sh
docker compose -f compose.yml -f compose.nvidia.yml config
docker compose -f compose.yml -f compose.nvidia.yml up -d renderer
docker compose -f compose.yml -f compose.nvidia.yml exec renderer /usr/bin/python3 /opt/scene-check-hardware.py --vendor nvidia
```

The override requests NVIDIA devices, `compute,utility,graphics` capabilities and Vulkan, selects the existing 2D WGPU backend and native 3D WGPU backend, and requires physical hardware. Its healthcheck queries **the actual native 3D capability endpoint** and rejects CPU, software Vulkan, OpenGL or any mismatching adapter. If WSL2 exposes only CUDA compute, the strict mode must fail instead of falsely advertising Vulkan. In that case use explicit CPU/auto locally, or a functioning Linux graphics-enabled host. This example does not implement a separate CUDA 3D raster engine.

Official deployment references: [Docker Desktop WSL2 GPU-PV](https://docs.docker.com/desktop/features/gpu/), [Compose GPU device reservations](https://docs.docker.com/compose/how-tos/gpu-support/), [NVIDIA driver capability configuration](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/docker-specialized.html). WSL2 GPU-PV `nvidia-smi` success is insufficient proof of Vulkan graphics. For local native execution outside Docker choose `run.py --backend gpu --gpu-vendor nvidia`; it verifies native Vulkan/PBR before continuing and terminates only its own server on failure. `--backend wgpu` permits an explicit non-strict WGPU adapter when supported and does not guarantee physical hardware.

### Illustrative vehicles (not observed traffic)

The preparation optionally places sparse **synthetic** sedan/van point models
on actual non-bridge/non-tunnel motor road lines. They do not represent real
vehicles, traffic conditions or routing. The original PBF and road attributes
remain unchanged. Separate generated layers are hidden in 2D and use tangent
heading in the 3D renderer. Defaults: 5 models per km, deterministic seed 1.
Set `--vehicles-per-km 0` to disable or choose up to 30; `--vehicle-seed` changes
the placement. At overview zoom models are simplified; detailed vehicle meshes
appear at z21. Both `prepare.py` and `run.py` accept these options.

### Optional real imagery comparison

Supply a locally downloaded, licensed, geographic GeoTIFF/COG with source credit (up to 128 MiB). The file is checksum-bound and remains outside Git. Only authorized real inputs are copied; no free basemap tile scraping.

    python run.py --binary /path/to/map-tile-render-gpu --pbf /path/to/region.osm.pbf --imagery /path/to/ortho.tif --imagery-attribution 'Provider, dataset, licence' --imagery-kind aerial --accept-dem-license --work work-ortho
    python gallery.py http://127.0.0.1:8087 work-ortho/gallery --manifest work-ortho/manifest.json --zoom 18 --imagery-layer real-imagery

The source must be a physical local byte RGB/gray/alpha georeferenced GeoTIFF/COG, ≤128 MiB / 64M pixels, with explicit operator credit. The script checks real raster footprint overlap against selected PBF bounds, transformed native ground-pixel spacing and whether nodata/masks may exist, not merely the presence of a CRS. `--imagery-kind aerial|satellite|other|unknown` is operator-declared, never detected or inferred. Default hybrid gallery camera is centered on the overlap; by default the mosaic must be inside the declared footprint, though internal nodata can still exist. Choose covered bounds or explicitly permit partial footprint using `--allow-partial-imagery` (launcher `--gallery-allow-partial-imagery`); the catalog records the limitation. `--imagery-layer auto` uses only the optional layer recorded in this prepared fixture. The source is hidden for standard 2D and synthetic PNG by default; enable it in the 3D editor's imagery panel. The hybrid PNG is a **render**, not an original satellite observation: the underlying local georeferenced input is operator-supplied (e.g. licensed aerial photography), while roofs, extrusions, clouds, seasons and sensor effects are estimated or simulated. Live 3D uses embedded glTF imagery and supports only the implemented interactive effects. The clean synthetic PNG variants never select this imagery.

Weather: manual weather/season always works offline. The optional fixed public [Open-Meteo forecast API](https://open-meteo.com/en/docs) is non-commercial-only and requests a map centroid with operator consent; live model weather code is interpreted into synthetic atmosphere, not measured satellite cloud pixels. Attribution remains beside the returned weather information.

The optional roof-projection toggle additionally maps operator-provided imagery onto upward-facing building roof decks; façades, simulated roof equipment, cars and vegetation remain generated geometry. Compare ground-only, roof projection and fully synthetic settings using the same view and sensor response. A native work budget may reduce *illustrative decorative mesh detail* rather than drop source building footprints; the response and gallery metrics record the detail profile.

### Validation (development)

`/usr/bin/python3 -m unittest -v test_regional_sources.py test_synthetic_vehicles.py test_complete_example.py` runs checks for bounded PBF/DEM acquisition, immutable cached sources, asset registry checksums, spatial overlap, strict Docker command construction and collision-free gallery bookkeeping. The gallery bookkeeping check uses mocked PNG responses only; it is not GPU/native-render evidence. Native rendering and Docker/NVIDIA readiness are tested separately by the actual capability/PNG endpoints.

### Actual project provisioning proof (V13.1 native API; V15 example scripts)

Against a dedicated loopback renderer and temporary project store using the actual prepared Monaco PBF/DSM/authorized aerial fixture, all five configured-source projects were created and activated by real native HTTP POST/PUT (200). Each had 18 shared sources, 5 ordered groups, 17 reusable style definitions and one palette. A title edit on one isolated test project produced a new native revision; rerunning the provisioner preserved that exact revision/title and all five existing projects. This verifies project persistence/activation, **not V15 PNG visual parity or physical GPU rendering**. No example gallery images are committed by this change; generate the actual current backend gallery locally.

Focused tests: `/usr/bin/python3 -m unittest -v test_regional_sources.py test_synthetic_vehicles.py test_complete_example.py test_ready_projects.py test_gallery_v17.py`. Mock HTTP tests verify catalog and provisioning control flow only; native project proof above was separate.


### Physical surface materials / Настройка материалов

In the existing layer editor: **3D geometry → Materials / Геометрия 3D → Материалы**. Select the physical material type (Water, Grass, Ground, Masonry, Asphalt, Neutral), roughness, metallic, ambient-occlusion coefficient, normal/microrelief strength and emission. The saved project API is revision-checked: read `GET /api/projects/<id>`, edit the selected layer's `style.scene3d.material`, and save through the existing project revision endpoint. Example material value:

```json
{"kind":"water","roughness":0.23,"metallic":0.0,"ao":1.0,"normal_strength":0.65,"displacement_m":0.0,"emissive":[0,0,0]}
```

GLB export keeps per-layer material identity and transmits roughness, metallic, normal scale, AO texture strength and emission to Blender / compatible Live 3D. Blender uses the already bundled CC0 grass/forest-ground maps plus stable world-space synthetic optical material variation, footprint-filtered bumps and water ripples. Native raster and Blender water differentiate the source-polygon shore from offshore for synthetic optics; these are **not observed water depths**. Georeferenced imagery is preserved rather than repainted. Real bathymetry requires a separately supplied measured raster. Procedural dark soil, grass, canopy, wetlands and seasonal snow are illustrative, not survey observations.

Water appearance has no repeated sine bands: a subdued aperiodic world-space spectral field varies offshore colour and small-scale normals, filtered by pixel footprint. The smooth shoreline optical shelf is configurable in **Геометрия 3D → Материалы → Вода**: `water_shelf_m` (0–2000 ground metres, default 520) and `water_shallow_mix` (0–1, default 1), separate from roughness / normal strength. Zero disables the shallow tint. This is purely an optical colour-absorption proxy based on distance to mapped shoreline; it cannot measure bathymetry, turbidity or water elevation. Blender uses the actual polygon coverage and complete halo, native CPU limits the band to its admitted pixel footprint, and measured imagery is untouched. Tilted Blender retains aperiodic surface optics but does not apply the nadir-only shoreline gradient. For real marine depth use verified bathymetry sources such as [GEBCO](https://www.gebco.net/data-products-gridded-bathymetry-data/gebco2026-grid) (coarse 15 arc-second global model, measured and estimated cells, not 7 m lake survey); a separate depth data path and appropriate vertical datum are required. No fabricated depth raster is supplied.

Saved `displacement_m` remains zero for untessellated polygon layers (the physical DEM must not be modified by a random material offset). Use the existing camera `geometry_relief_cm=0..30` control for supported roofs with known heights at z19–22. Normal/bump maps change shading, not georeferenced elevations.

### Physical forest instances and volumetric Blender weather

The ordinary **3D PNG → Blender Cycles / Eevee** tiles and **Весь экран · одним кадром** use the same projected scene. On classified woodland surfaces, Blender now instantiates physical oak, pine and broadleaf meshes from the bundled Kenney Nature Kit 2.1 (CC0) derivatives. The deterministic world-space lattice uses 7 projected metres and approximately 12 m nominal ground height, with per-instance height/rotation/species variation. Source triangles supply clipping, holes and draped terrain height. Overlapping wood polygons are deduplicated and relevant mapped water, paved roads, roofs and mapped tree geometry exclude conflicting illustrative roots. Original mapped tree points and layer features are still exported. The three shared prototype meshes are reused through Geometry Nodes, not copied into millions of separate GLB triangles. This is illustrative forest density, not an observed inventory or exact species/height. Measured imagery and strict elevated DSM modes retain their existing non-duplicating behavior; native Rust and Live 3D retain their own paths.

Instance placement no longer depends on zoom or pixel size. The textured forest floor remains under the physical trees. At fine pixel footprints, shared crown and bark materials add procedural colour variation and bump with smooth deciduous crown normals; at coarse footprints the microscopic texture is attenuated to avoid aliasing, while physical instance counts and topology remain unchanged. The shared CC0 crown silhouette is still low-poly. The worker logs the actual generated instance count, shared prototype faces, equivalent unshared faces and source-conflict exclusions. Available RAM and container limits determine admission: if all required instances cannot fit, the request fails with the typed `forest_proxy_memory_exhausted` message rather than silently dropping trees or claiming a full render. Device VRAM can remain a separate limit; render a smaller geographic extent if needed, or free resources. Changing samples does not reduce trees.

The existing **Погода** controls apply real participating-media shaders in Blender: clear means no volume, cloudy creates a finite cloud volume, fog creates a low layer, rain/snow create cloud + fog volumes and retain a fine precipitation overlay when resolvable. Auto, cumulus, stratus, cirrus and cumulonimbus use different illustrative height intervals and density fields; weather seed anchors the horizontal noise to map coordinates. Intensity 0 is clear. Volume scattering and shadow rays affect objects and terrain, including shadows on the ground, not only a postprocessed PNG. No duplicate legacy 2D cloud/fog grade is applied in Blender. Sensor blur, GSD, contrast and grain are still handled by RustMap. Nadir remains georeferenced; the tilted cartographic camera and its lighting are approximate. These clouds are generated illustrations of weather conditions, never satellite observations.

The existing request parameters are `weather=clear|cloudy|fog|rain|snow`, `weather_intensity=0..100`, `weather_seed` (unsigned 32-bit), `cloud_type=auto|cumulus|stratus|cirrus|cumulonimbus`, plus `blender_samples=1..4096`. Example in the current project UI: choose Cycles, whole screen, **Погода → Облачно**, type **Кучевые**, intensity 65%, then choose 64–256 samples (more samples reduce sampling noise, not the physical geometry). `x-map-3d-atmosphere: blender-participating-media-synthetic` attests an actual validated volume render; no cached PNG is reused across weather, seed, model/script or device changes. CPU Cycles is covered by the real HTTP tests; hardware CUDA/OptiX and Eevee graphics execution need validation on the target machine.

### Download PNG directly from the 3D viewport

Use **3D PNG → Скачать PNG** (download icon beside the map controls). The menu has three options:

- **Готовый кадр без повторного рендера** — downloads the current full-screen Blender frame exactly as received, after confirming the camera/settings identity. No tile requests or rerender are triggered.
- **Центральный тайл · 256 × 256** — downloads one current-center XYZ tile with the current renderer, device, layers, camera, weather and sensor parameters.
- **Все видимые тайлы одним PNG** — fetches the complete visible XYZ rectangle and composites whole 256×256 tiles in their original pixel grid. The output may extend to the outer tile boundary; it contains no editor chrome, labels from UI overlays or gaps and respects wrapped longitude at the antimeridian. This is intentionally distinct from the georeferenced, exactly cropped full-screen render.

Tile export uses the normal PNG endpoint and existing retry/cancellation behavior, shows progress, and does not save a partial mosaic when a tile fails or the browser cannot allocate the canvas. No additional generation or PBF import is required.
