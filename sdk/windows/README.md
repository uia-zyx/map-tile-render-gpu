# RustMap Studio native SDK — Windows x64 (internal development bundle)

The paired ABI-v1 Windows Release DLL and language wrappers call the same Rust engine in your application's process. No RustMap HTTP server, browser, localhost service or Docker is required.

## Quick start / Быстрый запуск

Extract into a short ASCII path such as `C:\dev\rustmap-sdk`. This archive is x64; use x64 Python 3.10+, Go 1.21+ with MinGW-w64 gcc for cgo, and PHP 8.1+ with the FFI extension. Install only the language toolchain you need. Windows may require the x64 Microsoft Visual C++ Redistributable. Toolchains/driver installers are not included.

From PowerShell in the extracted directory:

```powershell
.\smoke.ps1 -Language python
# or -Language go, -Language php, -Language rust, -Language all
```

The smoke verifies file checksums and generates PNG/RGBA outputs under `smoke-output`; each must exactly match the bundled native Rust reference. It installs the local Python wheel in a new venv without indexing PyPI; Go uses its local module and disabled network dependency resolution. No server starts. Rust's supplied reference executable is a standalone native Rust program, not a server. The optional PostGIS and GDAL examples are excluded from this local-only smoke. Windows CI runs these commands without a RustMap service and disables package downloads during the extracted smoke; it does not claim Windows OS network isolation. Existing Linux vector CI also runs all four languages in an isolated network namespace.

### Use in Python code

```powershell
$env:RUSTMAP_LIBRARY = Join-Path $PWD 'bin\map_tile_render_gpu.dll'
$wheel = (Get-ChildItem .\python\*.whl).FullName
python -m pip install --no-index --no-deps $wheel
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

### Go

Use the bundled Go module as a local dependency (and the included `native/rustmap_sdk.h` beside it). For a separate app add to go.mod:

```text
require github.com/uia-zyx/rust-map-studio/sdk/go v0.0.0
replace github.com/uia-zyx/rust-map-studio/sdk/go => C:/dev/rustmap-sdk/go
```

Set `CGO_ENABLED=1`, `CC` to your MinGW gcc, `CGO_LDFLAGS=-LC:/dev/rustmap-sdk/bin`, and add the absolute bin directory to PATH or place the paired DLL beside your executable. See `go/cmd/render/main.go` for direct use of `New(CPU)`, `LoadGeoJSON`, `RenderPNG` and `Close`. The GCC import library (`.dll.a`) is provided; it is not the runtime DLL.

### PHP

Set `RUSTMAP_LIBRARY` to the absolute DLL path and run:
```powershell
php -d ffi.enable=true .\php\render.php .\native\fixture.json .\php-map
```
The sample uses `php/NativeRenderer.php` directly. FFI is for trusted PHP application code, not an ordinary browser JavaScript API.

### Rust and C/C++

Use the provided versioned C header plus the DLL and appropriate import library. The native Rust crate source archive lives in `rust/`; from the extracted directory run `tar -xzf .\rust\rustmap-studio-0.2.1.crate -C .\rust` and depend on the resulting directory with
```toml
map_tile_render_gpu = { package = "rustmap-studio", path = "C:/dev/rustmap-sdk/rust/rustmap-studio-0.2.1" }
```
Use its `map_tile_render_gpu::sdk` module directly, see `rust/render_vector.rs`. Rust source builds require Rust 1.89+ and locked third-party dependencies installed/cached; this archive does not vendor the Cargo registry or compiler. The included executable demonstrates the engine without requiring a compiler.

## Scope

CPU vector GeoJSON geometry, native XYZ PNG/RGBA, local layer styles/composition are verified on Windows x64. Explicit WGPU/CUDA require your device and configuration; this does not verify physical GPU. This build omits optional sdk-gdal; raster entry points return a clear feature error. Direct bounded PostGIS is compiled into the paired ABI, but Windows database integration is not validated by this offline fixture (Linux CI verifies it). No vector MBTiles/OSM PBF data reader is exposed in this facade. See SDK-REFERENCE.md for API and feature limits. MIT covers project-owned code; dependencies/assets retain their own licenses. This internal development bundle is not a public registry or audited public release.
