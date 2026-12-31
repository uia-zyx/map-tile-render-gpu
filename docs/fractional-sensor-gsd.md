# Synthetic sensor sampling and display response
The 3D PNG endpoint supports `sensor=optical|pan|pixel|mono|none`. For optical and pan, the detector integrates exact fractional source-pixel overlap in linear premultiplied color, then reconstructs a continuous image. Pixel art uses nearest detector samples and intentional palette quantization. Mono is clean luminance conversion independent of detector sampling; no added noise unless the pan sensor is selected.

## Settings
- `gsd_cm`: 10–1000 (0.1–10 m/pixel on the ground at the reference latitude).
- `gsd_latitude`: optional fixed latitude in ±85.051129°, default the saved map center or equator when unavailable. The fixed reference avoids tile seams. Geographic scale varies away from the reference latitude in EPSG:3857.
- `blur`: 0–8 px Gaussian PSF; `motion`: 0–8 px symmetric directional exposure PSF, `motion_angle`: 0–359 degrees.
- `haze`: 0–60%; `noise`: 0–20; `noise_kind`: none, grain, simulated photon noise, stripes.
- `contrast`: 0–200 (100 neutral), `exposure`: -100–100 (±1 EV; 0 neutral), `saturation`: 0–200 (100 neutral, ignored by monochrome). These are display response settings, not measured satellite radiometry.

Detector coordinates use globally anchored fixed-point 1/65536 pixel increments, independent of tile span. A real 32–128 px halo covers neighboring detector cells and filters; the output is still a standard 256² XYZ PNG. The renderer retains its absolute source and work budgets. Geographic and geometry detail can never exceed real source accuracy.

The response reports X-Map-3D-GSD-Requested-M, X-Map-3D-GSD-Effective-Ground-M, X-Map-3D-GSD-Effective-Projected-M, X-Map-3D-GSD-Source-Ground-M (pre-sensor raster sample spacing), X-Map-3D-GSD-Reference-Latitude and X-Map-3D-GSD-Limit. A finer request than the available rendered sample spacing is limited to one source pixel; coarse requests exceeding the bounded halo are limited rather than claiming the requested scale. Pixel art has an additional minimum cell size. No GSD is claimed for pure monochrome or no sensor.

All settings participate in the derived-cache revision. Actual source imagery can be draped separately; the result remains synthetic or hybrid, never a new satellite observation.
