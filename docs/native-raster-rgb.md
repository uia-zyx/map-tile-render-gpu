# Experimental local RGB(A) GDAL worker

The existing raster path remains the default. Set `MAP_RASTER_RGB_NATIVE=1`
only for a controlled benchmark on Linux with `/usr/bin/python3` and the
system `python3-gdal` bindings (GDAL 3.6.2 through 3.x, including the default
Bookworm image). No driver, host package or CUDA changes are required.

The optional path handles ordinary cold **local physical GeoTIFF/COG**
windows, ordered Byte RGB or RGBA, source CRS available, and no hillshade or
non-identity display transform. GDAL owns reprojection, resampling, mask and
alpha propagation, TIFF and PNG encoding. A bounded worker runs the same
GTiff → PNG stages in `/vsimem`, rather than the two separate CLI processes
and physical intermediates. It returns the same raw TIFF and PNG cache keys
and bytes. Warm final and raw-display cache hits are unchanged. Other
formats, elevation, palette/multispectral sources and nonidentity display
transforms use the original CLI path. The native SDK is unchanged.

At most two workers (one on single-CPU systems), 30-second request deadline
including waiting for a worker, 30-second idle shutdown, recycle after 64
requests, no dataset retained between requests. A cancelled request owns its
worker: dropping it kills the child rather than returning an interrupted
process to the pool. Native errors/timeouts do not trigger another warp.
Explicitly unsupported source layouts or unavailable bindings use the
original CLI. The normal 32 MiB raw/output limits and 256 MiB temporary
budget remain; the child has a 768 MiB address-space cap and GDAL's 64 MiB
cache/warp working-memory limits. No network paths or shells are introduced.

## Local prototype measurements (GDAL 3.10.3, shared CPU host)

These are subprocess-inclusive synthetic COG measurements, medians of three
paired waves, with a maximum of two warm isolated workers. Each case had
identical raw TIFF/PNG bytes and includes response transfer. Real HTTP
A/B/A and Bookworm runtime validation are separate, not implied by this table.

| Tile / concurrency | CLI wall ms | Warm worker wall ms | CLI CPU ms | Warm worker CPU ms |
|---|---:|---:|---:|---:|
| 256 / 1 | 464 | 102 | 464 | 100 |
| 256 / 2 | 461 | 119 | 874 | 220 |
| 256 / 4 | 703 | 213 | 2573 | 400 |
| 512 / 1 | 646 | 324 | 638 | 320 |
| 512 / 2 | 705 | 629 | 1371 | 1260 |
| 512 / 4 | 781 | 904 | 3001 | 1740 |
| 1024 / 1 | 799 | 658 | 799 | 640 |
| 1024 / 2 | 1173 | 518 | 2301 | 960 |
| 1024 / 4 | 1383 | 1047 | 4896 | 1960 |

Cold startup is not free (448–1309 ms across these cases, some slower than
CLI). Warm two-worker RSS was about 55–71 MiB per process. Four concurrent
512-pixel requests could take longer due to the two-worker resource cap.
This is intentionally opt-in: measure cold/warm p50/p95, total CPU, peak RSS,
real source and cache performance before enabling a default on production
hardware. Existing CLI and native SDK remain supported.

`tests/native_raster_worker_smoke.py` exercises independent CLI byte oracles,
RGB/RGBA/NoData/masks, rotated and geographic CRS, COG, unsupported Float32,
source replacement, idle shutdown/recycle, actual HTTP A/B/A, cache alias and
raw-display reuse, process timeout/restart and disk-cache restart. The
separate **Native local RGB raster worker** workflow runs inside the actual
standard Bookworm image with networking disabled.
