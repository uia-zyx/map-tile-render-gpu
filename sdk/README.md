# RustMap Studio SDK / SDK разработчика

Two separate supported entry points:

| Interface | Runs where | Features |
|---|---|---|
| Rust native `map_tile_render_gpu::sdk` | In your own Rust process | reusable GeoJSON scenes, native XYZ PNG/RGBA, local vector composition, styles, CPU or explicit existing Vulkan/CUDA device |
| Python `rustmap_studio` | HTTP to a Studio server | project/style/source/layer management, catalog, query preview, asset upload, tile/composite/WMS PNG, diagnostics |

## Rust

The distribution name is `rustmap-studio`, with the existing Rust import
`map_tile_render_gpu` and CLI binary `map-tile-render-gpu`. The library can be used without opening a socket or
starting the UI:

```toml
[dependencies]
map_tile_render_gpu = { package = "rustmap-studio", path = "../rust-map-studio" }
```

```rust
use map_tile_render_gpu::sdk::{Backend, Style, Tile, VectorScene};

fn main() -> anyhow::Result<()> {
    let source = VectorScene::from_geojson(r#"{"type":"Point","coordinates":[0,0]}"#)?;
    let style = Style { point: [0.2,0.4,0.8,1.], radius: 8., ..Style::default() };
    let png = source.render_png(Tile::new(0,0,0)?, &style, Backend::Cpu)?;
    std::fs::write("tile.png",png)?;
    Ok(())
}
```

Include `anyhow = "1"` if using the example's return type. From the repo run
`cargo run --locked --example sdk-render-vector`.
A reusable scene supports the engine's native geometry, labels and vector
symbols, subject to existing font/geometry budgets. Data coordinates are WGS84
lon/lat. The facade rejects project masks, external pattern/point assets and
metatiles rather than silently dropping unsupported paint. For local bottom-to-top layers use `CompositeLayer { scene: &source,
style: &style, opacity: 1.0, blend_mode: BlendMode::Normal }` and
`render_composite_png(tile, &layers, Backend::Cpu)` (or RGBA). All 16 W3C
source-over blend modes use the server's shared pixel compositor; local
composition renders complete vector layers separately, not the server's
globally shared label layout. Database, raster, managed assets and advanced
project composition require the service API.

Explicit GPU backends use an already initialized
`gpu::Gpu` (Vulkan via asynchronous initialization) or `cuda::CudaRaster`.
No physical GPU is required for CPU; GPU requires compatible driver/device and
the existing engine configuration. No promise of automatic software fallback.
GPU runtime verification is separate from compilation and CPU tests.

## Python

See [Python SDK](python/README.md). Local install:
`python -m pip install ./sdk/python`. It is a dependency-free HTTP client,
not PyO3 or a native Python render backend.

## Проверка и выпуск / Verification and release

- `cargo test --locked --test sdk_native`
- `PYTHONPATH=sdk/python/src python -m unittest discover -s sdk/python/tests`
- `python -m build --wheel --sdist sdk/python` (install the build frontend locally when needed)
- `cargo package --locked` builds an internal crate package; inspect contents
  with `cargo package --list` before any distribution.

The project-owned code and SDK are MIT licensed (see the repository LICENSE).
This does not relicense dependencies, third-party data, fonts, or assets.
No PyPI/crates.io publication has been performed: the crate remains explicitly
non-publishable until the package-name ownership, registry credentials and
third-party content inventory are verified, and the owner authorizes release. Only then
configure PyPI trusted publishing, crates.io owner/authenticated release, and
a signed versioned GitHub release. Never commit tokens. Build and verify from a
clean commit before releasing; use TestPyPI first, verify installed wheels
and crate consumers. Version 0.1.0 is a development SDK, not a stable ABI.

**Русский:** Rust SDK встраивается в программу и использует движок напрямую.
Python SDK пока использует HTTP; для реализации нативного Python API
потребуется отдельно собрать и проверить биндинги. Собственный код и SDK распространяются по MIT; сторонние данные, шрифты и
библиотеки сохраняют свои лицензии. Публикация требует проверки имён
пакетов, стороннего содержимого и прав владельца.

### COG preparation

Use `cargo build --bin rustmap-cog` for real local GeoTIFF → lossless COG
preparation, or `map_tile_render_gpu::data::cog::prepare_local` in Rust.
The Python SDK uses saved project source IDs: `start_cog`, `cog_status`,
`cancel_cog`. See [COG preparation and bounds](../docs/cog-preparation.md).
