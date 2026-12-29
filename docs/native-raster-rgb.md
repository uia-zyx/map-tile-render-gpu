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


## Actual Bookworm HTTP benchmark (GDAL 3.6.2)

The full network-disabled Bookworm validation at commit `fa33052` used the
Rust HTTP server and a synthetic local COG. Three separate A/B/A server
runs per output size used the same 22 disjoint z18-aligned nonempty windows:
one first/cold request followed by three waves at each client concurrency
1, 2 and 4. Each WMS output comprises 1, 4 or 16 source tiles respectively.
Every request was witnessed by exactly that number of successful
`raster_source` stages and layer PNG cache misses, with zero hits. The
native run recorded exactly 462 native worker renders, and each legacy
run recorded 462 source warps. All 66 decoded RGBA images matched the
independent legacy path exactly in both comparisons. The standalone
15 raw TIFF + PNG byte oracles and cache/lifecycle gates also passed.

The following numbers are wall-clock and total CPU ms per wave, not
per tile or per client. Warm values are medians of three waves; cold is
one first request on a fresh process. For legacy, the displayed value is
the average of the two A/A medians (or first cold requests). RSS is a
10 ms sampled maximum of summed server/child RSS, not unique memory
(PSS) or an absolute peak.

| WMS output / clients | Legacy → worker wall ms | Speedup | Legacy → worker CPU ms | Legacy max → worker sampled RSS MiB |
|---|---:|---:|---:|---:|
| 256 / first cold | 119.85 → 86.78 | 1.38× | 110 → 80 | 72.3 → 85.2 |
| 256 / warm 1 | 118.23 → 15.38 | 7.69× | 120 → 10 | 75.6 → 86.8 |
| 256 / warm 2 | 120.94 → 21.15 | 5.72× | 240 → 50 | 128.4 → 150.6 |
| 256 / warm 4 | 238.11 → 32.81 | 7.26× | 470 → 60 | 130.7 → 152.4 |
| 512 / first cold | 177.24 → 111.48 | 1.59× | 630 → 200 | 223.4 → 148.1 |
| 512 / warm 1 | 178.08 → 37.13 | 4.80× | 650 → 60 | 230.1 → 150.2 |
| 512 / warm 2 | 337.60 → 64.05 | 5.27× | 1260 → 120 | 442.3 → 153.6 |
| 512 / warm 4 | 675.44 → 120.86 | 5.59× | 2520 → 270 | 442.9 → 156.3 |
| 1024 / first cold | 705.65 → 207.50 | 3.40× | 2585 → 350 | 227.7 → 156.2 |
| 1024 / warm 1 | 700.00 → 144.09 | 4.86× | 2545 → 230 | 247.5 → 163.3 |
| 1024 / warm 2 | 1359.06 → 291.35 | 4.66× | 5150 → 540 | 476.8 → 180.3 |
| 1024 / warm 4 | 2700.43 → 480.66 | 5.62× | 10255 → 1010 | 462.5 → 184.5 |

The worker can have a **higher RAM footprint on small (256 px) requests**
because one or two warm processes remain resident; larger concurrent
requests used less sampled RSS here than multiple simultaneous CLI
processes. CPU counters have coarse 10 ms ticks. Native startup and
recycling are included; not every warm wave had zero startup. These are
CPU-only synthetic COG results on one hosted Bookworm runner, not a
guarantee on other datasets, machines, GPUs or raster formats.

The earlier repeated-URL HTTP A/B/A output intentionally measures warm
final-PNG replay, resampling/composition and encoding, not uncached GDAL
warps. It showed no consistent material speedup and is not included in
the table above. Disk cache and already prepared PNG hits are unchanged.

Keep the CLI default. Enable `MAP_RASTER_RGB_NATIVE=1` explicitly only
on compatible Linux local Byte RGB(A)/COG workloads after measuring
their latency, CPU, RSS and cache-hit mix. In the standard Compose project,
set the variable in the project-local `.env` (passed via `env_file`) and
recreate the single selected renderer service; omit it or set it to `0`
to return to CLI. This is not an implicit change
to the primary server default or native SDK.
