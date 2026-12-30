# Tegola vector cache layout benchmark — 2026-12-30

**Actual result: PASS.** This is a validation-branch experiment, not a production change or a new cache default.

- [Exact GitHub Actions run 52710469325](https://github.com/uia-zyx/rust-map-studio/actions/runs/52710469325), [job 163131170882](https://github.com/uia-zyx/rust-map-studio/actions/runs/52710469325/job/163131170882).
- Tested commit `d0a75d296e99f64f0c262ff38dbdf3fd964bf33a`, parent `33bd52c01b37f82e3457fcf2f9221252c1704d89`.
- Complete artifact: [real-cache-layout-benchmark, ID 18224809316](https://github.com/uia-zyx/rust-map-studio/actions/runs/52710469325/artifacts/18224809316), 730,342 bytes, SHA-256 `ceee6d65df8aa80c5c765de99a8cdb8375db424ce2c979927654103c3d43daec`.
- Same official public Geofabrik North Caucasus source (OpenStreetMap/ODbL), 130,332,838 bytes, SHA-256 `88e6a4be6c4545b357bb5be662a4ecf6df9c886c52ae39bc6aa2938c5c85b9b0`; MD5 `6156c2f84bee80193ef752e6fa86bd2a`.

## Method

One real PostgreSQL/PostGIS import and one renderer build on the GitHub Ubuntu runner; identical 24 logical style leaves, source, requested coordinates, render settings, and modes balanced across two rounds: aggregate → group → per-layer, then per-layer → group → aggregate. Each mode starts with a separate project/cache directory; PostgreSQL shared buffers were deliberately not flushed between tests. Final disk PNG caching was disabled for all modes. HTTP cold tests include source preparation; first warm native PNG tests include actual vector acquisition/decode/rasterization, rather than timings of repeated final PNGs. Restart tests restart the renderer while retaining verified vector files; they do not prove physical cold SSD reads because the OS page cache is not dropped. Every stored PBF includes its proof file.

| Physical storage model | Query groups | Configuration in test |
|---|---:|---|
| A: single aggregate PBF per physical XYZ | 5 | `MAP_TEGOLA_GROUP_CACHE=0` |
| C: PBF per compatible physical query group | 5 | `MAP_TEGOLA_GROUP_CACHE=1` |
| B: PBF per logical leaf | 24 | group mode + test-only `MAP_TEGOLA_BENCH_LAYER_SHARDS=1` |

Both grouped layouts can assemble a standard composite public PBF response. A and C use identical compiled query/source contracts. B deliberately disables compatible grouping; it does not change authorizations, property projection, geometry or paint semantics. The benchmark verified **72 request semantics across all six runs**, exact logical feature multisets including geometry commands and typed properties, and exact native RGBA output. An independent SQL oracle checked 48 leaf signatures. All 18 initial/restart/mutation phases passed. A paint-only update reused the existing map generation without SQL; changing the filter invalidated the generation and produced no stale rows. No direct PostGIS fallback was observed.

## HTTP latency

Each cell is **A / C / B, milliseconds**. For 8-client cohorts the statistic is the median of the two measured run p95 values, not the p95 of a large population. For one client it is the median of two individual request durations. Different cohorts target different deterministic coordinates; compare modes within the same row and zoom, not unrelated cold and warm rows.

| Workload | z9 | z10 | z14 | z18 |
|---|---:|---:|---:|---:|
| Cold PBF, one client | 330.4 / 338.5 / 679.7 | 177.3 / 207.1 / 299.7 | 12.4 / 16.7 / 79.5 | 19.2 / 12.9 / 34.5 |
| Cold PBF, same key, 8 clients | 513.9 / 557.0 / 811.5 | 230.7 / 332.2 / 586.0 | 54.9 / 24.2 / 65.7 | 12.9 / 20.2 / 63.4 |
| Cold PBF, mixed keys, 8 clients | 749.0 / 742.9 / 1852.3 | 467.5 / 520.8 / 649.4 | 23.1 / 28.2 / 79.0 | 38.7 / 36.0 / 86.1 |
| Warm PBF, mixed keys, 8 clients | 4.3 / 17.1 / 19.6 | 4.8 / 23.6 / 26.9 | 4.5 / 5.9 / 13.5 | 4.3 / 5.8 / 13.6 |
| PBF after process restart, mixed keys, 8 clients | 4.7 / 15.6 / 21.9 | 4.7 / 22.3 / 30.9 | 4.0 / 5.9 / 13.8 | 4.4 / 6.3 / 16.2 |
| Cold all-layer PNG, one client | 129.7 / 129.5 / 171.3 | 107.3 / 116.3 / 151.0 | 17.8 / 22.7 / 53.4 | 13.9 / 17.8 / 40.9 |
| All-layer PNG from warm vector cache, one client | 71.2 / 79.6 / 71.0 | 86.8 / 93.5 / 83.7 | 16.2 / 16.8 / 19.1 | 6.0 / 8.8 / 9.5 |
| All-layer PNG from warm vector cache, mixed keys, 8 clients | 109.8 / 144.9 / 132.6 | 208.0 / 182.3 / 227.4 | 20.9 / 22.3 / 31.5 | 20.5 / 20.9 / 33.0 |
| All-layer PNG after restart, mixed keys, 8 clients | 137.0 / 132.2 / 126.8 | 212.3 / 220.7 / 205.8 | 23.5 / 19.3 / 28.4 | 18.6 / 22.6 / 27.9 |
| Cold selective PNG, one client | 284.5 / 259.1 / 233.3 | 83.7 / 53.5 / 27.1 | 14.4 / 12.1 / 34.4 | 12.4 / 10.2 / 9.8 |
| Selective PNG from warm vector cache, mixed keys, 8 clients | 85.5 / 78.8 / 62.8 | 55.4 / 53.2 / 34.3 | 12.7 / 16.0 / 13.4 | 13.8 / 14.8 / 14.4 |
| Selective PNG after restart, mixed keys, 8 clients | 78.1 / 73.7 / 65.2 | 64.4 / 52.6 / 32.1 | 11.3 / 10.9 / 10.3 | 12.6 / 14.1 / 12.7 |

Example warm mixed-key public PBF at z10: A 1,370 requests/sec, C and B slower due to per-shard reads/validation/assembly; see the full artifact for every cohort and exact throughput. Warm mixed-key all-layer native PNG at z18 reached p95 20.5/20.9/33.0 ms; at lower z the much denser source makes that target harder. No general 20ms full map latency guarantee follows from these tests.

## Resource use

Values are measured after the identical initial workload (before restart and mutation). File counts include a separate proof file per PBF shard. Logical bytes are apparent sizes, allocated bytes use file block accounting; directory inode/metadata overhead is excluded. Disk figures are round 1; round 2 varied only slightly in compressed payload sizes.

| Metric | A aggregate | C group | B per-layer |
|---|---:|---:|---:|
| Data files + proof files | 33 + 33 | 98 + 98 | 353 + 353 |
| Data, logical bytes | 1,324,402 | 1,276,907 | 1,231,315 |
| Proof, logical bytes | 9,105 | 32,341 | 116,552 |
| Total logical bytes | 1,333,507 | 1,309,248 | 1,347,867 |
| Total allocated bytes | 1,552,384 | 1,966,080 | 3,850,240 |
| Allocated bytes relative to A | 1.00× | 1.27× | 2.48× |
| Renderer CPU, initial cohorts (s) | 4.88 | 5.85 | 6.36 |
| PostgreSQL CPU, initial cohorts (s) | 8.41 | 8.09 | 12.46 |
| Peak sampled renderer summed process RSS (MiB) | 436 | 441 | 452 |
| Peak renderer cgroup memory (MiB) | 410 | 405 | 418 |
| Runtime MVT SQL, initial cohorts | 32 | 32 | 32 |
| Runtime MVT SQL, restart cohorts | 0 | 0 | 0 |
| Direct source SQL during measured cohorts | 0 | 0 | 0 |

CPU figures sum the median per-cohort cgroup CPU deltas across the 76 initial cohorts; they are not isolated query CPU and exclude initial service startup. RSS and cgroup memory use different accounting. The startup and filter mutation phases are measured separately in the artifact. A single physical grouped SQL request may prepare several participating layer/query groups; statement count is not file count.

## Decision

- **Fastest full-map/public PBF:** the aggregate layout consistently wins warm full PBF retrieval and generally wins full native rendering, minimizes file operations and allocated disk, and is the best reference for whole-map delivery in this tested basic style.
- **Selective redraw:** physical per-layer storage is useful for some expensive low-zoom single-layer selections (z10 mixed-key p95 34.3ms vs 55.4ms aggregate), but its 2.48× allocated disk, 706 files, higher database CPU and significantly slower full PBF/cold paths make it a poor universal default.
- **Recommended architecture:** keep the existing verified query-group storage for a flexible native/shared cache, retaining one assembled standard public PBF for MapLibre. This is a compromise, not a claim that C outruns A. Group shards also provide the necessary isolation for private full-original/native-only groups and bounded independent group admission; those rich cases were not compared in this basic-style layout benchmark. Optimize full public response assembly and warm read coalescing first. A single aggregate store remains worth considering for compatible full-map-only workloads if it passes the same density, fidelity and recovery gates. Do not retain duplicate physical caches just to claim speed.

## Reproduce

The [exact workflow](https://github.com/uia-zyx/rust-map-studio/blob/d0a75d296e99f64f0c262ff38dbdf3fd964bf33a/.github/workflows/tegola-cache-layout-bench.yml) pins and verifies the public source artifact, builds once, runs the six balanced layouts and invokes [the strict comparison](https://github.com/uia-zyx/rust-map-studio/blob/d0a75d296e99f64f0c262ff38dbdf3fd964bf33a/tests/tegola_cache_layout_compare.py). The [workload definition](https://github.com/uia-zyx/rust-map-studio/blob/d0a75d296e99f64f0c262ff38dbdf3fd964bf33a/tests/tegola_cache_layout_bench.py) records all exact tile coordinates and selected logical layers. Download the existing verified result with:
```bash
gh run download 52710469325 -R uia-zyx/rust-map-studio -n real-cache-layout-benchmark
```
For a new run, use the validation branch and same pinned PBF (the workflow's temporary source artifact 18214897488 has limited retention; if expired, provide the exact PBF matching the digest above, not a silently newer regional snapshot). Use identical renderer/build flags, source DB and workload. Do not set the test-only layer-shard switch in production.

**Scope limits:** one real region, a compatible 24-leaf basic style, 1 and 8 clients, two balanced repetitions, Ubuntu hosted CPU renderer and same-machine HTTP. No physical GPU/CUDA or browser frame-rate measurement, no whole-world performance proof, no blanket rich-style or z14→22 original-parent fidelity claim. The separate complete-original parent test is not part of this benchmark.

