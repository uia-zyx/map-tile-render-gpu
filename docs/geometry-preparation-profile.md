# Native geometry preparation

This optimization is independent of database/source caching and GPU raster
submission. It keeps whole-feature simplification, source order, stroke/casing
order, line joins/caps, dash phase, masking and label/overlay contracts intact.
Round symbols cache the same native f64 sin/cos samples (including the TAU
closure). Round caps share consecutive exact points, line joins reuse their
unchanged chord step and direction, explicit line paths reuse the native tile
projection before join deduplication, and an interior segment retains exactly
the old Liang–Barsky reconstructed endpoints. The per-road paint state is
reset and reused instead of cloning unrelated style documents for every road.

Cased non-road paths may retain their existing Douglas–Peucker outcome between
the casing and interior passes, with a maximum of 262,144 owned coordinates
(roughly 4 MiB) and 16,384 entries per layer/grade. Past that allowance the
original computation runs again, with no geometry truncation and no new
render rejection. Long explicit paths (over 16,384 vertices) retain the
streaming stroke pass, so early work-budget checks are not preceded by a new
large buffer.

## Reproduce

From the repository on each exact commit, use the same Rust toolchain, machine
and build profile:

```sh
MAP_GEOMETRY_BENCH_LOOPS=11 MAP_CPU_THREADS=1 cargo run --release --example geometry_preparation_profile
```

On Windows PowerShell, set the two environment variables with `$env:` syntax.
The seven deterministic synthetic z9 fixtures include mixed points/lines/polygons,
attribute-driven roads with classes and layer/tunnel/bridge tags, generalization
with casing, contours, dashes, and polygon fills with holes and edge crossings.
The benchmark measures complete prepared Scene geometry, excluding source
loading/index construction, CPU raster, PNG encoding, and HTTP. It reports
ordered vertex count, SHA-256 of every vertex scalar bit (including color and
mask fields), SHA-256 of native CPU RGBA and per-workload median/p90. Compare
exact hashes on the same platform. Native geometry tests also compare original
clip arithmetic, round samples, and native/metatile projections directly.
These measurements do not measure physical GPU execution or guarantee the
overall request speed for a user's data.

## Local paired validation

Base `8fdeb334348dc3236f2fcffdf8227251f34220f6`. Both native renderer libraries were built with Rust 1.89, `-C opt-level=3 -C codegen-units=16`, same cached dependencies (not a full release/LTO build). Three alternating before/after rounds, seven timed samples each; pooled median of 21 samples per workload. Every ordered vertex and CPU RGBA SHA-256 matched in all 42 workload executions.

| Workload | Vertices | Before median, ms | After median, ms |
|---|---:|---:|---:|
| points | 250080 | 3.349 | 0.927 |
| mixed | 628353 | 16.619 | 12.081 |
| roads | 288231 | 14.167 | 12.882 |
| casing | 317328 | 7.937 | 7.142 |
| contours | 308316 | 8.800 | 8.429 |
| dashes | 121740 | 2.458 | 2.155 |
| polygons | 32157 | 0.899 | 0.728 |

Points (3.61×), mixed geometry (1.38×), dashed lines (1.14×) and attributed roads (1.10×) improved across all three pair medians. Casing and contour timings varied with shared-machine contention; no reliable acceleration claim for those workloads. Fill-only polygons are deliberately unchanged, and their timing variation is noise. A complete tile includes SQL/source waits, scene decoding, admission, raster, labels and PNG, so these results cannot be interpreted as total HTTP speedup. See actual service telemetry for the user's dataset/hardware.
