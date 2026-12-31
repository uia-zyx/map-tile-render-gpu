# RustMap Studio SDK / SDK разработчика

Native rendering is the primary embedding interface. The optional HTTP client remains a separate service-management interface for existing users.

| Interface | Runs where | Features |
|---|---|---|
| Rust native `map_tile_render_gpu::sdk` | In your own Rust process | reusable GeoJSON scenes, native XYZ PNG/RGBA, local vector and optional native RGB(A) raster composition, bounded direct PostGIS snapshots, styles, CPU or explicit existing Vulkan/CUDA device |
| Python `NativeRenderer`, Go `rustmap`, PHP `RustMap\NativeRenderer`, C ABI v1 | In your own process | reusable GeoJSON scenes, native XYZ PNG/RGBA, local vector composition and styles, optional native RGB(A) raster, bounded direct PostGIS snapshots, explicit CPU/WGPU/CUDA |
| Python `StudioClient` (legacy optional service client) | HTTP to a Studio server | project/style/source/layer management, catalog, query preview, asset upload, tile/composite/WMS PNG, diagnostics |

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
globally shared label layout. Managed project/catalog operations, project assets and advanced server
composition use the optional service API. Direct bounded immutable PostGIS
snapshots and optional local RGB(A) GDAL rasters are available in-process as
described below. Vector MBTiles/OSM PBF projects are not exposed by this
native SDK facade.

Explicit GPU backends use an already initialized
`gpu::Gpu` (Vulkan via asynchronous initialization) or `cuda::CudaRaster`.
No physical GPU is required for CPU; GPU requires compatible driver/device and
the existing engine configuration. No promise of automatic software fallback.
GPU runtime verification is separate from compilation and CPU tests.

## Native shared library (Python, Go, PHP and other C ABI consumers)

Build in the checkout:

```sh
cargo build --release --locked --lib
# Linux:
export RUSTMAP_LIBRARY="$PWD/target/release/libmap_tile_render_gpu.so"
```

This is the same Rust engine, built as a shared library. There is no HTTP
request, server port, browser, child process, or external render service.
The Windows and macOS filenames are normally `map_tile_render_gpu.dll`
and `libmap_tile_render_gpu.dylib`; platform build/runtime validation is
separate. Use [the versioned C header](native/rustmap_sdk.h) for C/C++ and
other FFI ecosystems. Native handles belong to a renderer, support repeated
tile renders, and release all allocations when the renderer is closed.
Style and blend options are the same typed renderer schema, not duplicated
language implementations. Ordinary XYZ PNG or raw RGBA8 output is returned
as bytes. Source GeoJSON may be supplied in memory or from a local file.
No database daemon is used by this local vector facade.

### Python

```sh
python -m pip install ./sdk/python
```

```python
from pathlib import Path
from rustmap_studio import NativeRenderer

with NativeRenderer("cpu") as renderer:
    scene = renderer.load_geojson({"type": "Point", "coordinates": [0, 0]})
    png = renderer.render_png(0, 0, 0, [
        {"scene": scene, "style": {"point": [0.2, 0.4, 0.8, 1], "radius": 8}}
    ])
    Path("tile.png").write_bytes(png)
```

`NativeRenderer("wgpu")` or `NativeRenderer("cuda")` explicitly requests
hardware, failing on unavailable devices rather than substituting CPU. The
Python wrapper is pure Python with ctypes; the shared library is a separate
native build artifact. See [Python SDK](python/README.md) for the optional
legacy HTTP management client.

### Go

Use cgo, a local C compiler, and the same shared library. On Linux:

```sh
export CGO_ENABLED=1
export CGO_LDFLAGS="-L$PWD/target/release"
export LD_LIBRARY_PATH="$PWD/target/release:${LD_LIBRARY_PATH:-}"
cd sdk/go
go run ./cmd/render ../native/fixture.json /tmp/rustmap-go
```

The Go module exposes `rustmap.New(rustmap.CPU)`, `LoadGeoJSON([]byte)`,
`LoadFile`, `RenderPNG(z,x,y,[]rustmap.Layer)`, `RenderRGBA`, `Unload`, and
`Close`. See [the working Go consumer](go/cmd/render/main.go).

### PHP

PHP is server-side scripting, not browser JavaScript. The following executes
in the PHP process without any RustMap server. Enable FFI only for trusted
application code; configure the library path at deployment, never from an
untrusted HTTP request.

```sh
php -d ffi.enable=true sdk/php/render.php sdk/native/fixture.json /tmp/rustmap-php
```

```php
require 'sdk/php/NativeRenderer.php';
$renderer = new RustMap\NativeRenderer('cpu');
try {
    $scene = $renderer->loadGeoJSON('{"type":"Point","coordinates":[0,0]}');
    $png = $renderer->renderPNG(0, 0, 0, [['scene'=>$scene,'style'=>['radius'=>8]]]);
    file_put_contents('tile.png', $png);
} finally {
    $renderer->close();
}
```

### Optional native raster layers (GeoTIFF/COG, raster MBTiles)

Build with the optional feature and install GDAL 3.7–3.x in the host
environment. The SDK dynamically loads the system library; it does not
bundle GDAL, drivers or their third-party licenses.

```sh
cargo build --release --locked --lib --features sdk-gdal
export RUSTMAP_LIBRARY="$PWD/target/release/libmap_tile_render_gpu.so"
# If system library detection fails, set RUSTMAP_GDAL_LIBRARY to the actual
# installed libgdal.so/.dylib/.dll, controlled by your application.
```

```python
with NativeRenderer("cpu") as renderer:
    raster = renderer.load_raster_file("/data/imagery.cog.tif")
    features = renderer.load_geojson({"type":"Point","coordinates":[0,0]})
    png = renderer.render_png(0,0,0,[
        {"scene":raster,"opacity":0.8},
        {"scene":features,"style":{"point":[0.9,0.2,0.2,1],"radius":8}}
    ])
```

Rust: use `sdk::LocalRaster::open(path)`, `LocalSource::Raster`,
`LocalSource::Vector { scene, style }`, `LocalCompositeLayer`, and
`render_local_png`/RGBA. Go: `LoadRasterFile(path)` returns a source handle.
PHP: `loadRasterFile($path)`. For raster handles omit vector style; opacity
and blend remain available. Release via the ordinary source unload function.

This slice accepts actual WGS84/other georeferenced **RGB(A) Byte** bands
with explicit color interpretations and a valid CRS/geotransform. It
warps directly in memory to 256x256 XYZ EPSG:3857 using GDAL's bilinear
resampling, NoData and alpha handling; composition uses the same native
compositor as vector paint. It rejects grayscale/palette/Float32/DEM,
missing CRS, vector MBTiles, remote VSI/VRT, and unsupported drivers rather
than silently coercing those datasets. GDAL runs on CPU; vector rasterization
still uses the requested native backend. No GDAL CLI, temp dataset, or HTTP
process is created by the native library. Host PROJ networking must be
disabled, and the bridge restores thread-local settings after render. The
warp has a cooperative progress deadline (not a hard subprocess kill).
Use a system GDAL library you administer and keep its licenses/notices
with any separate distribution.

### Direct PostGIS snapshots (no RustMap server)

The native SDK can fetch one bounded local/private PostgreSQL+PostGIS AOI
directly through the existing read-only spatial query and typed catalog
filter compiler. It uses full 2D WKB geometry (source EPSG:4326 or 3857),
not rasterized pixels or a rounded/clipped MVT. It rejects unsupported
geometry, oversized selection and uncertain render coverage. This is a
**one-time immutable geometry snapshot**, not the live server's persistent
disk/SQL cache. No database connection or credential stays in the scene.

```python
import os
from rustmap_studio import NativeRenderer

with NativeRenderer("cpu") as renderer:
    source = renderer.load_postgis(os.environ["MY_PRIVATE_POSTGIS_DSN"], {
        "schema": "public",
        "table": "roads",
        "geometry_column": "geom",
        "bbox": [37.2, 53.8, 38.2, 54.6],  # WGS84 west, south, east, north
        "filter": {"op": "eq", "column": "road_class", "value": "primary"}
    })
    png = renderer.render_png(12, 2476, 1311, [
        {"scene": source, "style": {"stroke": [0.8, 0.3, 0.1, 1], "width": 4}}
    ])
    # The SAME indexed geometry supports covered deeper zooms/restyles
    # without issuing another SQL query.
    detail = renderer.render_png(22, 2535456, 1342939, [
        {"scene": source, "style": {"stroke": [0.2, 0.4, 0.9, 1], "width": 3}}
    ])
```

Rust: `PostgisSnapshot::load(dsn, &PostgisSpec).await` plus
`LocalSource::Postgis { snapshot, style }` (or direct render methods).
Go: `LoadPostGIS(dsn, PostgisSpec{...})`. PHP:
`loadPostGIS($dsn, ['schema'=>..., 'table'=>..., 'geometry_column'=>...,
'bbox'=>...])`. C ABI: `rustmap_v1_postgis_load`, separate DSN and typed
source JSON strings. Source filters use catalog comparison/boolean operators
(eq/ne/lt/lte/gt/gte/is_null/is_not_null/and/or), validated against live
columns with bound SQL parameters. No arbitrary SQL text.

Coverage must include the requested tile and its native style-dependent
geometry/label halo. AOI is non-wrapping WGS84, at most 20 degrees on each
axis; source admission is bounded by the existing 20,000-feature / ~32 MiB
budget and conservative WKB validation. Shrink the region or select data
when refused. The existing native geometry budgets still apply. The snapshot
is read-only and uses separate unpooled bounded connection admission,
without changing the managed server pool or cache. It uses the engine's
NoTls driver for a **trusted private/local database only**, not a public
TLS connection. Protect credentials like any database client, use a
read-only DB role, and keep DSNs outside code/version control.

The data filter and AOI remain fixed until you explicitly load a new
snapshot; graphical styles can change freely within the fetched coverage.
No hidden source SQL at z22, no automatic partial/outside-AOI painting and
no promise of world-wide preload. Persistent MBTiles and live project
cache integration are separate capabilities.

### Scope, limits and backend details

The first C ABI exposes reusable local WGS84 GeoJSON scenes, all native
supported vector paint, and bottom-to-top local vector composition (16
blend modes). With optional sdk-gdal it also exposes physical local RGB(A) Byte GeoTIFF/COG and raster MBTiles sources. It also exposes direct bounded immutable PostGIS data snapshots (not the managed live server's project/SQL cache). It does not expose vector MBTiles / OSM PBF projects, DEM/Float32 raster, project assets, metatiles, WMS or the server's cross-layer label layout yet. Unsupported project masks and external pattern/point
assets are rejected by the existing SDK. These are not silently delegated
to a service. Rust already exposes additional engine modules directly.

A context can contain up to 128 scenes (32 MiB each, 128 MiB total input
bytes), up to 128 layers per composition, 4 MiB of layer JSON per request,
and at most 32 outstanding image buffers. The ABI uses numeric
process-local handles, checked errors and explicit destruction; raw Rust
allocation pointers never cross into the consumer. Use separate contexts
for parallel renders. Native geometry budgets still apply.

WGPU uses existing adapter settings (`MAP_GPU_BACKEND` and
`MAP_GPU_VENDOR`) and rejects software/unknown adapters in this facade.
CUDA uses the existing driver API, visible device ordinal
(`MAP_CUDA_DEVICE`) and installed kernel modules in the locations specified
by the engine; build/install the CUDA artifact as documented for the
renderer-cuda target. No driver is bundled. Preparation, labels, composition
and PNG encoding still run on CPU as in the underlying renderer. Physical GPU
execution is not established by CPU/compile CI. ABI v1 has an explicit version
check; source APIs are still development-version software.

Browser JavaScript/WASM is a separate target (browser sandbox and GPU
capabilities differ), not the PHP binding. Do not treat the native library
as a WebAssembly build.

## Проверка и выпуск / Verification and release

- `cargo test --locked --test sdk_native --test sdk_ffi`
- Native CI builds the C ABI, runs Rust/Python/Go/PHP readers in an isolated network namespace, and compares exact PNG/RGBA bytes against the native Rust reference. The optional GDAL job also compares direct raster pixels against the independent existing GDAL CLI route and tests generated alpha/NoData/COG/raster MBTiles fixtures. A separate direct PostGIS fixture runs actual four-language consumers with a read-only role, compares PNG/RGBA to independent geometry and counts spatial SQL for one load plus repeated/repainted z12 and z22 renders. To run raster integration locally: use a Python with osgeo.gdal and numpy, `python3 sdk/native/gdal_fixtures.py /tmp/rustmap-gdal-fixtures`, then `SDK_GDAL_FIXTURE_DIR=/tmp/rustmap-gdal-fixtures cargo test --locked --features sdk-gdal --test sdk_raster_native`.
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
and crate consumers. Version 0.2.0 is a development SDK with an explicit C ABI v1 contract; public registry releases remain gated.

**Русский:** Rust SDK встраивается в программу и использует движок напрямую.
Python, Go и PHP используют нативную библиотеку через C ABI v1. HTTP-клиент доступен отдельно для управления уже развёрнутым сервером. Собственный код и SDK распространяются по MIT; сторонние данные, шрифты и
библиотеки сохраняют свои лицензии. Публикация требует проверки имён
пакетов, стороннего содержимого и прав владельца.

### COG preparation

Use `cargo build --bin rustmap-cog` for real local GeoTIFF → lossless COG
preparation, or `map_tile_render_gpu::data::cog::prepare_local` in Rust.
The Python SDK uses saved project source IDs: `start_cog`, `cog_status`,
`cancel_cog`. See [COG preparation and bounds](../docs/cog-preparation.md).
