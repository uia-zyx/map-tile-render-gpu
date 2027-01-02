<h1 align="center">RustMap Studio</h1>
<p align="center"><strong>Independent Rust cartographic renderer and browser Studio</strong></p>
<p align="center"><a href="CONTRIBUTING.md">Contribute</a> · <a href="CODE_OF_CONDUCT.md">Code of Conduct</a> · <a href="docs/community/README.md">Community resources</a></p>
<p align="center">If RustMap Studio is useful to you, consider starring the repository or sharing a reproducible issue or improvement.</p>
<p align="center">Rust · wgpu · CUDA · PostGIS · Tegola · GDAL · MapLibre GL · React</p>
<p align="center"><a href="README.md">Русский README</a> · <a href="#quick-start">Quick start</a> · <a href="#regional-example">Regional example</a> · <a href="#workspace-guide">Workspace guide</a> · <a href="#api">API</a> · <a href="docs/CODE_LAYOUT.md">Code layout</a> · <a href="sdk/README.md">SDK</a></p>

<p align="center"><a href="docs/showcase/3d/showcase.mp4"><img src="docs/showcase/3d/preview.gif" width="100%" alt="Actual captures of 2D cartography, native 3D PNG, terrain, solar lighting, clouds and Live 3D"></a></p>
<p align="center"><a href="docs/showcase/3d/showcase.mp4">▶ 1080p presentation (silent)</a> · <a href="docs/showcase/3d/poster.webp">Still poster</a> · <a href="docs/showcase/3d/README.md">Capture provenance</a> · <a href="examples/scene3d/README.md">Ready 3D example</a></p>

**One Studio, several rendering paths.** Project sources and universal style definitions can feed 2D cartography, server 3D PNG and interactive geometry. The regional 3D example provides five editable projects (Natural, Aerial, Cartographic, Night, Terrain) and 69 camera/render presets. The presentation includes actual V17 HTTP renders of four simulated cloud profiles (cumulus, stratus, cirrus, cumulonimbus) and a roof-detail verification; earlier captures are individually versioned and labeled. The rendering paths have different supported effects; this is not a claim of full visual parity.

## From project data to 2D and 3D output

<p align="center"><img src="docs/showcase/3d/architecture.svg" width="100%" alt="RustMap source, shared project style, 2D and 3D renderer, and output architecture"></p>

| Mode | Output | Features |
| --- | --- | --- |
| **2D PNG / WMS / Atlas** | Server raster tiles and map sheets | Layer styles, generalization, masks, symbols, labels, grid and scale; up to 10K sheets where supported |
| **PBF + JSON** | MapLibre GL vector tiles/style and MBTiles | Compatible vector layers; managed Tegola cache or explicit direct SQL |
| **Server 3D PNG** | Ready raster XYZ tiles | Source mesh, elevation, PBR materials, day/dawn/sunset/night, simulated clouds and optical effects; raster/PBR or experimental CPU BVH ray tracing |
| **Live 3D** | GLB / OGC 3D Tiles local region | Interactive geometry and orbit camera, supported terrain and materials; effects may differ from server PNG |

3D scenes, atmospheric effects and estimated untagged heights are **illustrations**, not satellite observations or survey measurements. Georeferenced imagery can be a real input texture; Copernicus GLO30 is a DSM with approximate grounding, not a guaranteed DTM. Experimental CPU tracing has BVH intersections, hard shadows and a bounded mirror bounce; no hardware RT or full GI claim. Software Vulkan and CPU showcase captures are not a physical GPU performance benchmark. [3D engine detail](docs/3d-engine-comparison.md) · [Terrain and imagery](docs/3d-georeferenced-imagery.md) · [Earlier verified 2D Studio animation](docs/showcase/monaco/monaco-studio-workflow.gif).


The independent Rust engine combines thematic layers into one server-rendered PNG: vector geometry, imagery, rasters, hillshade, symbols and labels. Create a project in React Studio, connect data, design map styles without writing code, and export one region or an original framed print sheet. The engine does not need externally rendered basemap tiles to generate its own maps.

## Highlights

- One server-rendered PNG by default; optional separate PNG/MVT + JSON workflows.
- XYZ, WMS 1.1.1/1.3.0, bounded large PNG and streaming ZIP exports; exact original map sheets at up to 10K where capabilities allow.
- Four workspaces: Settings, Data, Map, Atlas.
- Project-scoped Tegola caching or explicitly uncached native SQL; compatible saved cache preparation runs automatically.
- [Portable standard MVT MBTiles export](docs/mbtiles-export.md), with revision fencing, progress/cancellation and a database-free reader.
- Project-scoped source management, file upload for supported GeoJSON/GeoTIFF, typed PostGIS catalog and filters, styling by geometry, masks, symbols, labels, scale and opacity.
- Terrain sources and hillshade, contours and elevation analysis; temporary analysis previews and persistent registered sources are different.
- CPU fallback and supported hardware GPU paths; automatic launcher selects a working configured backend. Physical performance must be verified on the target machine.
- Optional AI style proposals with explicit external-request controls, disabled by default.
- Russian and English Studio interface and in-app guide; project titles, source data, attribution and map rendering are not automatically translated.

## Real map showcase

<p align="center"><a href="docs/showcase/monaco/monaco-style-overview.webp"><img src="docs/showcase/monaco/monaco-style-overview.webp" width="100%" alt="Three actual Monaco map styles"></a></p>

Full-size screens (2560×1440): [topographic editor](docs/showcase/monaco/showcase-russian-topo-style-editor-z18.webp) · [city light](docs/showcase/monaco/showcase-city-light-ui-z17.webp) · [city night](docs/showcase/monaco/showcase-city-night-ui-z17.webp) · [live building fill edit](docs/showcase/monaco/showcase-city-light-building-fill-live-z18.webp) · [English UI](docs/showcase/monaco/showcase-russian-topo-english-z18.webp).

Actual public Monaco OSM PBF imported into PostGIS (10,714 objects); the isolated CPU renderer produced the maps and Studio screens. Screenshots are 2560×1440; the animated sequence contains real settled UI states, not real-time video. DEM was disabled. © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright), ODbL 1.0; extract by Geofabrik. [Source manifest](docs/showcase/monaco/source-manifest.json) · [Verified Tula sheet gallery and WMS detail](docs/showcase/topographic/README.md).

## Quick start

**Simplest:** double-click `start.cmd` on Windows, or run `./start.sh` on Linux/WSL. Select the root app or a prepared region, then Auto, CPU, WGPU or CUDA. Requires Docker and Python 3.10+. Studio opens after the server passes its health check. Existing images are reused; the importer runs only when explicitly requested.

CPU, WGPU/auto and CUDA use independent local tags: `map-tile-render-gpu:cpu-local`, `map-tile-render-gpu:wgpu-local`, `map-tile-render-gpu:cuda-local`. `--no-build` (alias `--skip-build`) forbids compilation; a missing standard tag may be made from an existing compatible standard image. Use `--mode cpu --build`, `--mode wgpu --build` or `--mode cuda --build` to explicitly refresh that family. See [Docker startup and storage](docs/docker-start.md).

Requirements: Docker Compose 2.24.4+ and Python 3.10+. Clone this repository and run the launcher from its root:

**Linux / WSL2 / macOS**

```sh
python3 tools/start_renderer.py
```

**Windows PowerShell**

```powershell
py -3 tools/start_renderer.py
```

Open the address printed by the launcher (normally <http://localhost:8080/studio>). The interactive guide is in Studio; for the English native documentation, open <http://localhost:8080/docs?lang=en>. Change the Studio language using the global language control, which preserves your project and edits.

```sh
# CPU only
python3 tools/start_renderer.py --mode cpu
# Require a confirmed hardware GPU, no silent CPU fallback
python3 tools/start_renderer.py --require-gpu
# Diagnostics without starting
python3 tools/start_renderer.py --probe-only
# Stop the current profile
python3 tools/start_renderer.py --stop
```

**Prebuilt GitHub Release images:** `python tools/start_renderer.py --release v1.2.3 --mode cpu` (example version). Add `--example` for a prepared region or select `--mode cuda` for NVIDIA. No local build; private GHCR packages require login. [Release policy and images](docs/releases.md).

There is one root Compose. The ordinary regional example uses only `examples/compose.yml`: healthy PostGIS, one-shot validated import/bootstrap, then the renderer. No host Python launcher is required. Existing valid generations are reused and no input PBF is read or redownloaded. CPU, WGPU NVIDIA/DRM, WSLg and CUDA profiles are selected after hardware checks. Automatic mode can use CPU; strict GPU mode fails if a supported hardware adapter is unavailable. Do not start all GPU profiles simultaneously: renderer services share the configured port. Direct `docker compose up --build` starts the basic profile and does not perform the launcher's automatic hardware selection. Projects and PostgreSQL volumes are preserved while switching.

## Regional example

The example uses a current **complete OSM PBF snapshot**, PostgreSQL/PostGIS, Osmium Tool and the same Rust engine. New managed imports use Osmium thematic physical partitions; previously imported Flex generations and saved projects remain readable without automatic reimport. There is no fixed region.

1. The default pinned [Geofabrik snapshot](examples/store/vector/default-source.json) is `examples/store/vector/north-caucasus-fed-district-261229.osm.pbf`. Fresh ordinary Compose bootstrap downloads only that exact archived file if missing and the generation store is empty; it never substitutes `latest`. For another region set `MAP_PBF_DIRECTORY` and `MAP_PBF_FILE` in the ignored `examples/.env.local` (absolute Windows paths use forward slashes).
2. The compact tracked `examples/.env` contains only essential public demo settings. Automatic and tuned defaults are loaded from `examples/config/*.env` by Compose; the commented [advanced reference](examples/config/.env.advanced) is not loaded. Keep existing custom settings in the optional ignored `.env.local`; see [configuration and migration](docs/configuration.md). Set your own strong `POSTGRES_PASSWORD` and random `MAP_READER_PASSWORD` in the ignored `.env.local`; do not commit secrets. Docker Desktop must be allowed to read the PBF directory.
3. Use `IMPORT_MODE=auto` (default) to verify committed input/manifest, skip unchanged vector import and recover only missing verified managed assets or ANALYZE. For a new PBF, auto merges snapshots safely and retains the previous generation. Known input with changed coverage/terrain settings reports the required explicit rebuild rather than silently reimporting. `append` merges snapshots by type/ID/version; `replace` publishes a new snapshot only after complete successful preparation. Do not edit the PBF during import.
4. Choose `DEM_MODE=auto` to retrieve real Copernicus GLO30 data for the region. The bundled example enables public GLO-30/GLO-90 by default (`DEM_ACCEPT_COPERNICUS_LICENSE=1`). Read the [Copernicus DEM terms](https://dataspace.copernicus.eu/explore-data/data-collections/copernicus-contributing-missions/collections-description/COP-DEM); set `DEM_ACCEPT_COPERNICUS_LICENSE=0` if you decline automatic downloads. `manual` uses an existing local georeferenced GeoTIFF with mandatory source attribution; `off` disables terrain explicitly. Automatic terrain import fails on incomplete coverage rather than synthesizing elevations.

```dotenv
# examples/.env.local
MAP_PBF_DIRECTORY=C:/GIS
MAP_PBF_FILE=my-region.osm.pbf
IMPORT_MODE=auto
DEM_MODE=auto
DEM_ACCEPT_COPERNICUS_LICENSE=1
```

From the repository root (Windows, Linux or WSL):

```sh
cd examples
docker compose up -d --build
```

Studio defaults to <http://localhost:8082/> after successful preparation. The ordinary startup never replaces or reimports a confirmed generation. To explicitly change data, stop the renderer(s), configure the new PBF, run `docker compose run --rm -e IMPORT_MODE=append importer manual` (`replace` only when intended), then `docker compose up -d`. If preparation fails, preserve previous data; never delete volumes to repair an import. Choose the appropriate GPU profile only when hardware is available; the optional host launcher is not required for Compose startup.

See [the current regional example configuration](examples/README.md) for precise import limits, manual DEM paths, storage, backup/migration and local secret handling. The [static example asset manifest](examples/store/asset-manifest.json) covers shipped 2D/3D presentation presets, SVG symbols, PBR maps, vegetation/models and provenance; `python tools/example_store.py` creates missing local copies only. Files and project data reside in the example's `store` directory, while PostgreSQL uses a separate named volume. Live renderer output reflects the prepared data, not a third-party basemap.

## Workspace guide

### 1. Data

- Create or open a project, choose an allowed source and add it to the project. Upload supported files to the project library first; then add a layer using that source.
- PostGIS metadata and typed fields are available from the permitted catalog. SQL previews show parameterized templates, not executed queries or exposed credentials.
- Configure the render mode and view the active actually available renderer in Project settings. Selecting a render preference in Studio does not reconfigure Docker.
- Save changes explicitly. The source and project layer are separate: deleting a layer never deletes its underlying source.

### 2. Map & styles

- Use + to add groups and layers. Right-click a tree node or use ⋯ for context actions. Drag node handles between siblings or into groups, or use explicit move actions.
- Select a layer to edit geometry-specific controls. Configure fill, line and point styles, categorized colors, masks, opacity, blend, labels and scale ranges.
- Add typed AND/OR filters and apply them to the map. Apply style changes for preview, then save project settings to publish them to server tiles.
- Draw SVG symbols/patterns or upload supported assets. Registered permanent DEM/hillshade is rendered into server PNG; temporary terrain analysis overlays require a multilayer map mode. Use the legend only when needed.
- The combined server PNG mode is the main workflow. Separate PNG or optional MVT + PNG modes are for compatible layers and JSON styles.

### 3. Sheets & export

- Select a rectangle with On map or use Current view.
- **Map sheet:** choose cartographic template, scale, grid, CRS, zone, square 2K–10K resolution, DPI and ordering. Verify parameters on the server and download the original PNG. Map extent, actual DPI, sheet index and projection depend on the selected region and template. Soviet and USGS-inspired international layouts do not claim official historical or national indexing outside valid areas.
- **WMS / XYZ:** for one image, choose BBOX, exact width and height, projection and a valid zone; verify projected bounds and download one PNG. The browser does not slice or stitch the output. Large WMS is offered only when the server confirms the capability. For tile sets, download a PNG ZIP, inspect `manifest.json` and check `complete: true`. The JSON plan contains request addresses, not images.
- Large exports may take minutes. Cancellation stops the browser wait; server work already started may continue.

### Optional AI

AI styling is off by default. Configure a trusted local OpenAI-compatible provider on the server; see [AI documentation](docs/GIS_AGENT.md). Local browser configuration requires explicit operator permission. API keys remain server-side (runtime memory or trusted server environment), never in browser/project storage; legacy browser retention is removed. An existing server key may be reused only for the identical fixed HTTPS destination. Review context before sending an external request, and review proposals before applying and saving. Never publish AI endpoints or credentials without appropriate access control.

## API

| Endpoint | Purpose |
| --- | --- |
| `GET /healthz` | Actual renderer backend and hardware/software availability |
| `GET /layers`, `GET /api/catalog` | Configured map layers and permitted sources |
| `GET /tiles/{layer}/{z}/{x}/{y}.png` | 256×256 XYZ tile |
| `GET /wms?SERVICE=WMS&REQUEST=GetCapabilities` | WMS capabilities |
| `GET /wms?SERVICE=WMS&REQUEST=GetMap&...` | One PNG for selected BBOX and dimensions |
| `GET /wms/capabilities`, `GET /wms/projections`, `POST /wms/plan` | Size limits, registered CRS/zones and validated bounds |
| `GET /exports/sheets/capabilities`, `POST /exports/sheets/plan`, `POST /exports/sheets` | Sheet support, validated plan and original PNG |
| `POST /exports/xyz` | Streaming XYZ PNG ZIP with manifest |
| `GET /api/projects`, `GET/POST/PUT /api/projects/{slug}` | Active project list, access, create, update |

For project tiles, WMS or exports, use the same path under `/api/projects/{slug}`. See details in the [storage specification](docs/PROJECT_STORAGE.md), [XYZ export contract](docs/xyz-export.md), [scale denominator reference](docs/scale-denominator.md) and [request security documentation](docs/request-security.md).

## Testing and limits

```sh
cargo test --locked
cd web
npm ci
npm test
npm run build
```

See the [GitHub Actions runs](https://github.com/uia-zyx/rust-map-studio/actions) for actual native HTTP, Docker, real regional, and browser validation. GPU capability probes and software paths are not proof of physical adapter performance on every host. Large exports have work, memory and time budgets. The root demo uses synthetic geodata; the regional example uses your acquired data and optionally real DEM. Raster warp and hillshade use GDAL on CPU. Compatible vector operations may be accelerated by supported GPU backends. MVT is optional and is not a replacement for arbitrary complex vector/raster styles.

## Data attribution

© [OpenStreetMap contributors](https://www.openstreetmap.org/copyright), ODbL 1.0.

Produced using Copernicus WorldDEM-30 © DLR e.V. 2010–2014 and © Airbus Defence and Space GmbH 2014–2018 provided under COPERNICUS by the European Union and ESA; all rights reserved. The organisations in charge of the Copernicus programme by law or by delegation do not incur any liability for any use of the Copernicus WorldDEM-30.

The independent cartographic styling is not an official map product. User and third-party data retain their own attribution, licenses, and geographic metadata.

### Object inspector (read only)

In Map & styles, open Map objects and click an object geometry. Table pages up to 50 records of the saved layer filter at all scales. Map queries observe saved visibility, scale and PostGIS/feature visibility predicates. Highlight geometry is bounded to 1024 coordinates and may be absent for large shapes. This first geometric query excludes labels, shared-placement points, grouped/masked objects and raster pixels; it is not a final PNG color picker. WMS 1.3.0 `GetFeatureInfo` uses `CRS`, `I`, `J`; 1.1.1 uses `SRS`, `X`, `Y`. Copy the GetMap parameters and add `QUERY_LAYERS`, `INFO_FORMAT=application/geo+json` (or `application/json`), `FEATURE_COUNT=1..50`. Scoped table endpoint: `GET /api/projects/<project>/layers/<id>/attributes?offset=0&limit=20`. Root equivalents omit the project prefix. Public viewer is disabled.

Operator process/container environment `MAP_FEATURE_INFO_COLUMNS` allows up to 16 simple scalar column names; defaults: `name,category,class,kind,ref,osm_id,ele,ELEV,highway,building,natural,waterway`. Nested values, record IDs and other attributes are omitted; strings max 256 characters, response max 2 MiB. Never include sensitive column names. PostGIS pages are read-only and time bounded, with the saved filter; pages are not a single transaction snapshot.

### Layer rendering diagnostics

Studio's combined map explicitly sends `recover_sources: true` in its POST composite request. A configured PostGIS connection outage, missing table/geometry column, incompatible saved filter or source feature/byte/vertex budget omits only that layer while rendering remaining layers as one PNG in original order. A dependent target is also omitted if its required mask fails, including inverted masks. Invalid request, authorization/permission, unknown renderer, projection and raster failures remain strict.

Partial PNGs carry `X-Map-Partial: true`, `X-Map-Diagnostic: <id>` and `Cache-Control: no-store` and are never inserted into the full-tile cache. `GET /api/projects/<project>/diagnostics/<id>` returns safe layer/source codes scoped to the current snapshot (32 reports for 60 seconds). Studio shows partial map warnings, inline layer badges and source/mask details. Explicit Retry sends `fresh: true`, bypassing the exact PNG and PostGIS bytes caches. All failed layers produce a clearly marked transparent partial PNG, distinct from a genuinely empty tile. Ordinary GET, WMS, XYZ ZIP and native metatile routes remain strict; no partial Studio PNG enters export. Public sample recovery is disabled.

### Map address search

Optional manual place lookup through a self-hosted or authorized Nominatim-compatible service; public OSMF mode is off by default and requires an explicit local operator decision after reading the [usage policy](https://operations.osmfoundation.org/policies/nominatim/). [Configuration and limits](docs/place-search.md).

## HTTPS / SSL

Optional HTTPS for every renderer: `python tools/start_renderer.py --https --mode cpu`. [Local CA trust and public domain guide](docs/https.md).
