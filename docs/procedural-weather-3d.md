# Procedural 3D PNG weather
World-aligned synthetic atmospheric profiles: clear, cloudy, fog, rain, snow; intensity 0–100; summer, spring, autumn, winter; uint32 seed. No actual weather observations, forecasts, clouds from satellite imagery, measured snow depth, or physically ray-traced atmosphere.

Two altitude layers of nonperiodic (except global longitude wrap) multiscale domain-warped density, sun-directed projected shadows, slope-like cloud edge lighting, opacity and analytic fog are sampled on a world-registered 2–8-pixel lattice with frequency fade at coarse zoom. At local zooms a cloud can cover the entire scene, while at broad zooms the synoptic distribution stays visible. Rain streaks and snowflake-like points are deterministic world-grid effects that fade out when below resolution; they are not animated precipitation. Ground wetness and seasons approximate source RGB grading with a green vegetation heuristic, not a land-cover classification or actual snow mesh. Clear + summer is exactly no-op. Night reduces scattered illumination without introducing a second sun.

## Server integration contract
Add `pub mod oblique_weather;` to `src/engine/mod.rs` and import `WeatherOptions` + module in 3D PNG endpoint.
- Params/query: `weather:String="clear"`, `weather_intensity:u8=50`, `season:String="summer"`, `weather_seed:u32=1`.
- Parse and validate: `let weather = WeatherOptions::from_names(&p.weather,p.weather_intensity,&p.season,p.weather_seed).map_err(bad)?;`
- Hash only active effects: `if weather.active(){h.update(b"procedural-weather-v1");h.update(weather.bytes());}` in final PNG identity. No duplicate geometry cache.
- After source raster and enhanced geometry lighting, before sensor processing/crop: `oblique_weather::apply(rect,camera,light,weather,&mut rgba_source)?;`. No new halo required; existing halo is supported.
- Frontend camera: `weather`, `weatherIntensity`, `season`, `weatherSeed`. Label simulated weather; add query to PNG source. No source mutation. The live renderer needs its own real browser scene weather implementation (not claimed here).

Tests: same scene independently rendered siblings match metatile postprocess byte-for-byte, all modes and seeds distinct, broad zoom cloud field nonuniform. Actual original synthetic fixture rendered with `rustc --edition=2021 -O tools/oblique_weather_fixture.rs -o /tmp/weather-fixture`; use the fixture input described in [oblique PNG documentation](oblique-png-tiles.md). Output folder argument contains six local-view PPMs + a wide cloud-field proof. 512² shared CPU single-run postprocessing measurements: clear 0 ms, cloudy25 ms, fog25 ms, rain33 ms, snow57 ms, spring131 ms (contention-variable; not hardware benchmark).
