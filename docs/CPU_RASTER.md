# CPU triangle raster

The CPU renderer uses the same four sample positions per pixel, top-left edge
ownership, triangle paint order, coverage masks, alpha compositing and RGBA
resolve as before. Large triangle bounding boxes are processed in 8×8 sample
blocks. An affine edge's conservative extrema identify wholly covered or wholly
empty blocks; boundary blocks still evaluate exactly the old four sample
predicates. Small bounds skip block classification. The GPU path is unchanged.

This is a geometry-raster optimization, not a change to the tile, PostGIS,
raster, or project caches. It should primarily help broad fills and diagonal
thin geometry with large bounding boxes. GDAL, source queries, geometry
preparation, labels and PNG encoding can remain the limiting stages. No
hardware-dependent throughput claim is made.

The original rasterizer remains a test-only byte oracle. Run the same-build
optimized synthetic benchmark without rebuilding the full dependency graph:

```sh
rustc --edition=2021 -O --test tools/bench_cpu_raster.rs -o /tmp/cpu-raster-bench
/tmp/cpu-raster-bench --ignored --nocapture
```

It checks exact RGBA, reports the number of per-sample predicate groups,
additional block-extrema evaluations, and the median of five alternating
old/new runs. Wall-clock timings are informative only, not a CI threshold or
a measurement of whole-map latency. Standard Cargo tests separately validate
masked, translucent, clipped, reversed-winding, seam and mixed meshes. The
existing native HTTP and real regional Docker smoke tests run in the same CI.

## CPU parallelism

The renderer now also splits substantial triangle work into disjoint row bands
(maximum four per tile). Every band visits the original ordered triangle list,
uses global tile coordinates for edge tests and masks, and resolves its own
pixels within the existing buffers. Tiny or low-density meshes remain serial.

`MAP_CPU_THREADS` is a **process-wide total of active raster threads**, including
the caller and any helpers (not a number of helpers per request). Default / auto
uses Rust's available CPU estimate, capped at 16; a numeric setting is clamped
to 1..available CPUs and that cap. `MAP_CPU_THREADS=1` forces serial rasterization.
Invalid nonnumeric settings use auto. To override within Docker, set this
environment variable in the renderer service's environment. No Compose change
is required for automatic selection.

Concurrent requests acquire one available slot and reserve only immediately
available additional slots, so they cannot each spawn a full pool. Existing
WMS/sheet tile concurrency, database permits and GDAL/GPU work limits are
unchanged; this budget governs CPU triangle painting/resolving, not all other
native libraries. There are no additional per-band frame buffers. If the OS
cannot start a helper, the tile is rerendered serially.

The same standalone benchmark also compares the already optimized serial block
raster against row bands on the same fixtures, reporting detected CPUs and
actual worker count, with median timings only (no timing assertion). Cargo
tests force 1, 2, 3 and 4 workers and compare exact RGBA, including masked,
translucent and seam geometry. The real HTTP smoke compares exact XYZ and
multi-tile WMS PNG bytes with `MAP_CPU_THREADS=1` and `4` (the latter respects
detected CPU availability). Whole-map speed also depends on geometry, source
I/O, styling, PNG encoding and machine load.

## Sparse sample resolve

Before MSAA resolve, each row band samples at most 16 stratified pixels. If
at least one quarter of those samples have all 16 premultiplied channel
values exactly zero, that band uses a resolve loop that clears fully empty
pixels directly. Dense bands keep the original inner loop without an empty
pixel branch. The heuristic selects work only: it never changes coverage,
geometry, sample positions, alpha math, mask arithmetic, or rendered bytes.
Nonzero RGB at zero alpha and non-finite values still follow the old path.

A standalone optimized Rust 1.89.0 engineering comparison used the exact
old source at `0010d412` and the candidate in the same process, serial
`MAP_CPU_THREADS=1`, separately pinned CPUs, warmed fixtures, and 16 calls
per variant ordered ABBA. It measured native `cpu_masked` at 256² and
`cpu_viewport` at 512² / 1024², including allocation and rendering.
All 15 generated meshes (opaque, translucent, 250 points, area-scaled
point density, mixed polygons and native-size masks) had byte-identical
RGBA. Median thread CPU time for the 250-point fixture:

| Tile | Trial 1 old → new | Trial 2 old → new |
|---|---:|---:|
| 256² | 2.301 → 1.324 ms | 1.567 → 1.024 ms |
| 512² | 7.950 → 4.655 ms | 14.105 → 7.358 ms |
| 1024² | 34.290 → 23.154 ms | 54.252 → 43.592 ms |

The isolated resolve stage also used preallocated identical premultiplied
sample buffers and alternating ABBA/BAAB; these are median thread CPU
times, not end-to-end rendering or whole-map latency.

| Tile | No empty pixels | About 90% empty pixels |
|---|---:|---:|
| 256² | 2.158 → 2.065 ms | 1.281 → 0.708 ms |
| 1024² | 22.568 → 22.650 ms | 29.398 → 16.018 ms |

Full-raster dense and mixed timings varied in both directions on the
shared host, with extreme p95 outliers. There is no aggregate throughput,
p95, cold SQL, GPU or physical-hardware performance claim. The sparse
speedup was repeatable in both serial trials and isolated resolution.
Correctness is tested by the existing byte oracle, worker/viewport parity,
and explicit all-zero, negative-zero, nonzero RGB at zero alpha,
non-finite sample and stale-output checks.
