# V16 continuous clustered cloud morphology

The previous V14/V15 cellular-cloud arrangement produced evenly spaced,
similar-looking puff bodies at regional zooms. V16 replaces discrete body
placement with a continuously varying, world-periodic weather field:
two separated horizontal coverage scales (32 and 12 km), decorrelated
domain warps at 8.8 and 6.6 km, seven 3D noise octaves, variable cloud-top
elevation and multi-scale erosion. The weather field controls cloud
coverage and the same continuous density is used by raster and hit-aware
RT weather. Seed variation yields broken cloud fields, denser fronts and
sparse irregular fragments rather than one similar egg per cell.

Lower direct scattering/highlight gain reduces blown-out circular
highlights. The RT cloud pass now uses 12 view samples and 4 sun samples
per contributing step, matching raster view/self-shadow quality.
All ray integration remains bounded; no hardware or weather observation
is claimed. It remains a stylized procedural terrain atmosphere.

The per-request optical ray cache also evicts and resumes caching when
its existing 32,768-entry bound is reached, instead of permanently disabling
new cache inserts for the remainder of a large metatile. Cache eviction
does not change sampled values or tile/halo seams.

Native tests: 37 passed; includes periodic field density, physical
cloud/sun ray integration, clear identity, actual-height clipping, selected
solar direction, independent sibling/halo and full-cache eviction equality.

Visual proof: independent native reference-plane replay over the actual
V15 clear DSM z11 2x2 (512 square) region 1065/745..1066/746, with the
same nadir camera, intensity85, seeds5/14/42. The clear input is a native
real-data render; the replay is not a fresh V16 full server or actual
per-pixel DEM hit. The result removes the regularly spaced discrete
ellipsoids, with irregular connected shapes and shadows. Seed14 is dense;
seed42 is more sparse. Some smoothing remains at regional pixel scale.
Shared CPU timings vary substantially under concurrent machine work.
The final 512² RT weather-only replay was roughly 10–20 s, raster weather
0.5–1.3 s (not full render or physical GPU measurement). The bounded
cache correction was verified numerically, not a universal speed claim.
