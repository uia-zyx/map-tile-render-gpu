# Experimental 3D-rendered PNG tiles

The `experiment/oblique-png-tiles` branch adds a separate 3D renderer, not a tilted copy of an existing PNG or the 2D painter. Core `engine::oblique_raster` is a deterministic Rust CPU reference: indexed world-space polygon roof triangles, vertical facade triangles, road surfaces, z-buffer and directional lighting; a separate flat-ground shadow pass darkens only the visible ground. It can also rasterize explicit 3D terrain grids and local triangulated OBJ meshes through a bounded scene API. `Day` and `Night` are deterministic lighting presets; night is an ambient approximation (not local artificial luminaires or PBR).

## Camera and XYZ contract

A fully perspective camera cannot produce ordinary georeferenced XYZ cells that stitch across arbitrary viewpoints; every tile would have its own vanishing points. For a useful raster tile layer the camera is fixed globally and orthographic. Projection onto the image plane is followed by inverse ground foreshortening. For any ground position `(x,y,0)`, projected x/y remain exactly existing EPSG:3857 XYZ ground coordinates. Above ground, the roof moves away from the camera by `h*tan(tilt)` along the camera azimuth; depth determines which 3D surface is visible. The result is a ground-registered oblique 3D image (non-perspective), with true occlusion and light/shadow; it can be displayed on the ordinary north-up map without MapLibre geometry or browser GPU 3D. Changing camera position or lighting requires a different tile set/cache namespace. Pixel-centre rasterization is global: a child tile is a byte-identical crop of a metatile for identical scene content. Integration must load a buffered region including complete upstream objects, never extrude artificial walls at clipped PBF boundaries.

## Implementation roadmap / limits

- CPU reference uses strict triangle and sample-work budgets. No GPU performance claims. The existing wgpu backend is a natural second backend for GPU indexed 3D meshes, offscreen color/depth textures and PNG readback; compare byte/geometry parity with CPU, then add hardware-dependent benchmarking.
- Supported scene primitives are opaque triangles, polygon prisms, ground strips, explicit terrain height grids, and triangulated OBJ vertex/face input (bounded, no external texture/MTL loading). Proper DEM resampling, terrain-conforming buildings/roads, standard glTF/GLB instance registry, PBR materials, tree model instances, labels, and multi-light/fog/shadows on elevated terrain need dedicated adapters and validation. No invented measured height: use declared attributes (`height` in metres, levels times explicit floor height) or a documented operator-selected *estimated* fallback.
- Rust ecosystem options for the hardware stage: [three-d](https://github.com/asny/three-d) supports Rust OpenGL/WebGL and offscreen targets (native headless context must be proven); [Filament](https://github.com/google/filament) is a C++ PBR renderer with glTF and offscreen output, requiring an FFI and packaging plan; [Bevy headless renderer](https://github.com/bevyengine/bevy/blob/main/examples/app/headless_renderer.rs) has an offscreen example but introduces a much larger game ECS runtime. No additional dependency is introduced in the CPU reference.
- Render cache must include project/source revision, camera tilt+azimuth, lighting, scene style/geometry options, algorithm version, z/x/y and output size. Persist final PNG only, continue using the existing authorized vector/Tegola source architecture (no second vector cache). Serve cached image fast; build aligned metatile/group on cold request with existing admission and exact crop semantics.

## Experimental server integration

Start the existing branch renderer normally (`MAP_RENDERER=cpu` is sufficient); `GET /tiles3d/capabilities` advertises the independent CPU engine. Examples:

```
GET /tiles3d/16/39612/20491.png?tilt=45&azimuth=135&lighting=day&fallback_height=10
GET /api/projects/<slug>/tiles3d/{z}/{x}/{y}.png?tilt=45&azimuth=135&lighting=night&fallback_height=10
```

The endpoint uses saved vector layers (or an explicit `layers=forest,roads,buildings` list of authorized IDs), source filters and zoom visibility. Local vector and explicitly direct/authorized PostGIS paths consume complete geometry. Tegola never switches to SQL: if an active cached layer lacks complete original geometry, Auto mode paints it flat instead of extruding fabricated clipped walls; explicit Building mode returns a clear coverage error. The initial prototype omits raster/hillshade, external vector MBTiles, point symbols other than tree primitives, labels, mask composition, alpha blending, complex 2D paint effects. 3D tiles are not advertised in public viewer mode. Managed layers with insufficient authorized padding return a coverage error; compiler retention of all 3D attributes and full building geometries is a follow-up. No 2D path is replaced.

The optional saved `style.scene3d` defines `role`: `auto`, `ground`, `building`, `tree` (point crown/trunk mesh), `omit`; `height_field` (default `height`), `levels_field` (default `building:levels`), `level_height_m` (default 3.2), `fixed_height_m` (optional authored override), `fallback_height_m` (estimated, default 10), and optional RGB material `color`. Physical heights are converted into local Web Mercator scale using `cosh(northing / 6378137)`; heights are bounded at 300 m with capped/estimated metrics. The renderer does not invent a measured elevation or silently claim clipped polygons as complete. Full terrain and external model attachment remain engine/API capabilities rather than connected project sources.

Saved final PNGs use the existing bounded project RAM/disk cache, with a **separate versioned 3D key** (camera/lighting/height/layer selection, tile, source lineage; project revision and style identity are part of existing scope). Local immutable vector requests render aligned 2×2 metatiles and store four complete native PNG crops. Managed schedules retain individual XYZ requests to respect declared coverage. Concurrent cold 3D work is serialized under bounded global admission, with a cache recheck; direct SQL never uses the finished image cache. No second vector cache is created. HTTP output uses `X-Map-3D-Cache: hit|rendered`, `X-Map-3D-Backend: cpu-reference` and Server-Timing for diagnosis.

In Studio, the **3D-тайлы / 3D tiles** workspace tab opens the same GIS camera with only the new server-side PNG scene layer. Its small menu chooses day/night, tilt, bearing, and global estimated fallback. The layer inspector in 3D mode exposes per-style object type, attribute bindings, explicit or estimated height, floor height, and material color; save the project to apply updated 3D scene styles. The ordinary Map tab returns to the 2D renderer. Atlas/inspection/drawing are not a 3D picking/export system in this first experiment.

## Reproducible experiments

The checked-in original synthetic GeoJSON (not surveyed map tile data) can be used without the full server:

```sh
rustc --edition=2021 -O --test src/engine/oblique_raster.rs -o /tmp/oblique-tests
/tmp/oblique-tests
rustc --edition=2021 -O tools/oblique_fixture_render.rs -o /tmp/oblique-fixture
python tools/oblique_fixture_input.py | /tmp/oblique-fixture /tmp/oblique-results
```

This produces actual Rust 1024×1024 CPU raster images (PPM) for overhead, daylight and night; the explicit varying test heights are only illustrative estimates. Example CPU render-only measurement on the shared Linux test host (not a physical GPU benchmark), 9,004 triangles, p50 of five runs: overhead 63.8 ms, oblique day 69.1 ms, night 55.0 ms. PNG encoding, SQL, disk and HTTP are excluded; results depend on complexity and hardware.

For native HTTP/cache verification, run `cargo build --locked --bin map-tile-render-gpu` then `python tests/oblique_http_smoke.py target/debug/map-tile-render-gpu /tmp/oblique-http`. It verifies a cold 3D request, byte-identical warm hit, sibling hit from the same metatile, separate lighting/camera tiles, and unchanged 2D route. Optionally install Playwright, build web and provide `CHROME_BINARY` to exercise the actual Studio 3D tab and screenshots.

Native HTTP validation of the CPU branch (actual server, synthetic GeoJSON, unoptimized debug renderer with only debug symbols stripped to shorten executable fingerprinting): day cold 897.6 ms, same PNG warm 4.9 ms, same-metatile sibling hit 8.6 ms; a saved project change to a fixed 27 m building height + new RGB material produced a different PNG and fresh cache scope; its next request hit, and after fully restarting the server its identical PNG was read from persisted disk (99.7 ms including loading the saved project and disk read). This is a functional/cache baseline, not a production throughput or GPU benchmark. The actual native source adapter test also distinguished one supplied metric height, one inferred floor-count height and one estimated fallback (three full building meshes). The older 2D layer PNG remained independently available.

The 3D browser source uses two bounded foreground fetch lanes (no prefetch), like the existing unified PNG mode. This prevents a cold map viewport from flooding the native admission queue. The browser smoke captures only after real 3D HTTP responses arrive and the visible tile indicator shows all requests settled without an error.

Native Studio browser regression passed at z17 with a saved synthetic project: dedicated 3D tab, all visible day PNG tiles loaded (no loading indicator or tile errors), actual per-layer 27 m height inspector, all visible night PNG tiles loaded after switching lighting, and return to ordinary 2D map. The final screenshots were captured only after the actual HTTP tile indicator settled. Verified again that day/night/overhead PNG hashes were retained and the persistent PNG remained an exact hit after server restart; local wall-clock times varied with concurrent cloud compilation, so no benchmark extrapolation is claimed.
