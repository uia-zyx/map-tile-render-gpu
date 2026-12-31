# RustMap Studio v0.2.1

This version packages the validated regional import, cache, storage and UI fixes
added after v0.2.0. The native C ABI remains **v1**. The previous tag and any
published assets remain unchanged.

## Data and rendering

- New OSM PBF imports in the managed example use Osmium Tool with thematic
  PostGIS tables, initial spatial indexes and complete exported tags. Existing
  managed generations are preserved and may be reused without reimporting.
  Relations not represented by Osmium are reported and retained in the source
  PBF; report mode and strict import validation remain explicit.
- PostGIS remains the default. The optional ClickHouse and GeoParquet/DuckDB
  stores have direct, read-only rendering support and their own example
  profiles. They do not replace the managed Tegola cache or implement arbitrary
  PostGIS SQL semantics. Comparisons used real regional data, not a 1 TB planet
  import; no planet-scale throughput claim is made.
- PNG disk-cache hits can be served from a bounded RAM layer; cache-off/source
  semantics and revision invalidation are preserved. In the repeated, warm
  regional benchmark the measured median fell from 108.58 to 23.93 ms on that
  shared test host. This is not a cold-render or GPU speed guarantee.
- The UI defers nonessential tools, reducing the initial decoded JavaScript
  payload by approximately 10% in the tested desktop/mobile Chromium build.
- Exact buffered point selection and regional atlas readiness are validated
  against real regional data. If a previously prepared Tegola bundle is still
  active, prepare and activate a new one; old data is not reinterpreted.

## Installation and builds

Source users can update from `main` and use the existing example launcher:

```sh
git pull --ff-only origin main
python3 tools/start_renderer.py --example --setup --open
```

The release workflow verifies CPU, software Vulkan/WGPU, compiled CUDA kernels
and the managed importer before publishing the versioned images. CUDA is the
2D compute renderer; physical GPU hardware has not been benchmarked by hosted
CI. Immutable GHCR tags are `cpu-v0.2.1`, `wgpu-v0.2.1`, `cuda-v0.2.1`, and
`importer-v0.2.1` under `ghcr.io/uia-zyx/rust-map-studio`; they become available
only after the release image workflow succeeds. CPU and WGPU share the normal
image digest. Alternate example store services retain their separate Compose
profiles.

## SDK

The synchronized application, Rust crate, Python SDK and web package version is
0.2.1. The release builds the wheel and source distribution, Rust source crate,
Linux and Windows x64 native SDK archives, and SHA-256 checksums. The native
Rust/Python/Go/PHP consumers are tested before attaching files. GitHub release
assets do not constitute a PyPI or crates.io publication.

Source and third-party data licensing remains as documented in the repository.
