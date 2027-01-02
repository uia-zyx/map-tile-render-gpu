# Procedural 3D PNG weather
World-aligned synthetic atmospheric profiles: clear, cloudy, fog, rain, snow; intensity 0–100; summer, spring, autumn, winter; uint32 seed. No actual weather observations, forecasts, clouds from satellite imagery, measured snow depth, or physically ray-traced atmosphere.

Two altitude layers of nonperiodic (except global longitude wrap) multiscale domain-warped density, sun-directed projected shadows, slope-like cloud edge lighting, opacity and analytic fog are sampled on a world-registered 2–8-pixel lattice with frequency fade at coarse zoom. At local zooms a cloud can cover the entire scene, while at broad zooms the synoptic distribution stays visible. Rain streaks and snowflake-like points are deterministic world-grid effects that fade out when below resolution; they are not animated precipitation. Ground wetness and precipitation remain synthetic RGB effects. Complete-source synthetic PNG scenes now change known forest/foliage, grass, scrub, cropland, bare ground and roof albedo before lighting (CPU raster, GPU raster and CPU ray tracing). Explicit solid crowns and grass blades retain their seasonal class through placement and terrain grounding, without changing geometry or extra per-face memory. Evergreen needles remain green in autumn; winter snow weights on evergreen crowns and roofs depend on upward face slope. Water, asphalt, unlit materials, unclassified walls, woody trunks and glass are excluded. This is illustrative snow cover, not measured snow depth or an actual snow mesh. Legacy scenes and real imagery retain their existing PNG grading; Live 3D uses exported semantic material tags and local shader uniforms. Clear + summer is exactly no-op. Night reduces scattered illumination without introducing a second sun.

## Server integration contract
Add `pub mod oblique_weather;` to `src/engine/mod.rs` and import `WeatherOptions` + module in 3D PNG endpoint.
- Params/query: `weather:String="clear"`, `weather_intensity:u8=50`, `season:String="summer"`, `weather_seed:u32=1`.
- Parse and validate: `let weather = WeatherOptions::from_names(&p.weather,p.weather_intensity,&p.season,p.weather_seed).map_err(bad)?;`
- Hash only active effects: `if weather.active(){h.update(b"procedural-weather-v1");h.update(weather.bytes());}` in final PNG identity. No duplicate geometry cache.
- After source raster and enhanced geometry lighting, before sensor processing/crop: `oblique_weather::apply(rect,camera,light,weather,&mut rgba_source)?;`. No new halo required; existing halo is supported.
- Frontend camera: `weather`, `weatherIntensity`, `season`, `weatherSeed`. Label simulated weather; add query to PNG source. No source mutation. The live renderer needs its own real browser scene weather implementation (not claimed here).

Tests: same scene independently rendered siblings match metatile postprocess byte-for-byte, all modes and seeds distinct, broad zoom cloud field nonuniform. Actual original synthetic fixture rendered with `rustc --edition=2021 -O tools/oblique_weather_fixture.rs -o /tmp/weather-fixture`; use the fixture input described in [oblique PNG documentation](oblique-png-tiles.md). Output folder argument contains six local-view PPMs + a wide cloud-field proof. 512² shared CPU single-run postprocessing measurements: clear 0 ms, cloudy25 ms, fog25 ms, rain33 ms, snow57 ms, spring131 ms (contention-variable; not hardware benchmark).

## Blender Cycles / Eevee: ground fog and cloud scattering

For the server-side Blender render path, weather is an actual participating medium with a closed volume boundary, not the native 2D fog recipe above. Height is measured locally from DEM facets (not from the source-wide elevation reference, roofs, or vegetation). The worker samples the exact exported terrain into a bounded, world-aligned height texture; no new terrain elevation is invented at missing samples. If no DEM facets exist, the worker reports an explicitly flat synthetic reference. Clouds use synthetic profile altitudes relative to the source vertical datum zero. Mountains can physically intersect clouds. Weather remains a simulated scenario and is not satellite-observed weather.

Parameters available for both XYZ and full-screen Blender PNG:

| Query | Default | Range | Meaning |
| --- | ---: | --- | --- |
| `fog_height_m` | 100 | 5–1000 | approximate top of fog above local terrain |
| `fog_visibility_m` | 160 | 20–5000 | meteorological visibility used to estimate extinction, i.e. how far visible contrast survives; lower means more opaque |
| `weather_anisotropy` | 35 | 0–85 | phase-function scattering directionality in percent, larger values scatter more strongly along the incident light direction |
| `weather_intensity` | 50 | 0–100 | multiplier of extinction / cloud coverage; zero is clear |

For example, `renderer=cycles&weather=fog&weather_intensity=85&fog_height_m=65&fog_visibility_m=160` places dense low fog over actual terrain; `weather=cloudy&cloud_type=cumulus&fog_height_m=650&fog_visibility_m=1000&weather_anisotropy=80` gives clouds above a faint aerosol layer and allows physically lit shadow/scattering structures when the solar direction and camera are suitable. It does not paint artificial shafts or guarantee them for every view. Rain and snow retain the existing synthetic falling-particle effect after Blender's volumetric shading. Sensor haze is a separate optical simulation. The seasonal selector changes surface materials alone, so winter snow cover and falling snow remain independent.

### Online NASA GIBS basemap

The existing basemap tab reads the provider's daily WMS time dimensions for Terra MODIS, Aqua MODIS and NOAA-20/21 VIIRS. Automatic selection uses the newest advertised date, preferring the finer nominal source if several dates tie. Manual selection exposes recent published dates (and historical dates within the advertised intervals). The selected image may be cloudy or missing over a particular region; empty imagery is not attached. The square-pixel WMS envelope may extend by less than one source-grid cell to cover the full viewport without altering georeferencing. Imagery has nominal resolution 250–375 m, not building-level detail.

For an operator-managed enterprise proxy only, the renderer accepts `MAP_NASA_HTTPS_PROXY` (HTTP/HTTPS proxy URL, no request-supplied values) and optionally `MAP_NASA_CA_BUNDLE` (PEM CA bundle path inside the container). TLS verification remains enabled; NASA requests are restricted to the fixed, allowlisted HTTPS WMS endpoint without redirects. By default neither is configured.
