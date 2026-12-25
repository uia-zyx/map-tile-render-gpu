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
existing native HTTP and real Monaco Docker smoke tests run in the same CI.
