# RustMap Studio Python SDK (0.1.0)

This package exposes **in-process rendering** via NativeRenderer, plus the optional typed HTTP client for server/project management.
Install from the repository:

```sh
python -m pip install ./sdk/python
```

### Direct local rendering (no HTTP)

Build the library in the repository with `cargo build --release --locked --lib`,
then set `RUSTMAP_LIBRARY` to the compiled shared library
(e.g. `target/release/libmap_tile_render_gpu.so` on Linux).

```python
from pathlib import Path
from rustmap_studio import NativeRenderer

with NativeRenderer("cpu") as local:
    scene = local.load_geojson({"type":"Point","coordinates":[0,0]})
    png = local.render_png(0,0,0,[{"scene":scene,"style":{"point":[0.2,0.4,0.8,1],"radius":8}}])
    Path("map.png").write_bytes(png)
```

Use `load_file` to load a local GeoJSON file, `render_rgba` for straight
RGBA8, and `unload` to release individual indexed scenes. There is no
HTTP server, subprocess or networking. With the optional sdk-gdal build and installed GDAL 3.7–3.x, load georeferenced RGB(A) Byte GeoTIFF/COG or raster MBTiles via `load_raster_file(path)`; raster layers omit vector style and can be blended with vector layers. Use `load_postgis(dsn, spec)` for a bounded, typed, immutable geometry snapshot directly from a trusted local/private PostGIS database; covered restyles/zooms use the index without further SQL. Multiple local vector layers can
be composed in paint order. For WGPU/CUDA use an explicitly configured
physical device and installed kernel as appropriate, not a silent fallback.
See [SDK scope and ABI](../README.md) for platform/backend limits.

### Optional HTTP client (server already running)

```python
from pathlib import Path
from rustmap_studio import StudioClient, Tile, ApiError

studio = StudioClient("http://127.0.0.1:8080")
print(studio.health())
print(studio.projects())
# Use actual IDs returned by the server.
layers = studio.layers()
if layers:
    tile = studio.tile(layers[0]["id"], Tile(0, 0, 0), renderer="cpu")
    Path("map.png").write_bytes(tile.data)
    print(tile.cache, tile.partial)
```

The client also supports project creation, revision-checked complete draft
activation, layer-style patching, sources, catalog, attributes/SQL template
preview, asset uploads, legends, TileJSON, composite PNG, WMS GetMap,
and diagnostics receipts. For a composite render, check `partial` before
treating the image as complete; fetch `diagnostics(result.diagnostic_id)` in
the same project. HTTP failures raise `ApiError` with status, code, request ID
and structured details. Network/invalid responses raise `TransportError`.
No automatic retries, no silent GPU fallback, no credential storage. HTTPS is
recommended for remote connections; use the caller's configured authorization
header when needed. The timeout is the underlying socket timeout; a bounded
response size protects memory. Set a smaller limit where appropriate.

Style and filter JSON are validated by the server, not a separate SDK schema.
Use `PreviewLayer` with its typed `BlendMode` (all 16 W3C source-over modes);
`studio.composite(Tile(0,0,0), [{"id":"a","blend_mode":"luminosity"}])`
uses the actual server layer ID and rejects an unknown blend before sending.
Server `health()["style_features"]["blend_modes"]` reports the supported values.
Server operator permissions and route-specific limits still apply.
OAuth and public registry publication are not provided by the HTTP client.

**Русский:** NativeRenderer вызывает локальный Rust-движок непосредственно из Python. StudioClient отдельно обращается к серверу и не сохраняет ключи.
Результат включает состояние кеша и признак частичного изображения.
Изменение слоя сохраняет весь проект с проверкой текущей ревизии.

Project-owned client code is MIT licensed; third-party content remains subject to its own terms.

### COG jobs
```python
job = client.start_cog("project-a", "saved-imagery", kind="imagery", block_size=512)
status = client.cog_status("project-a", job["id"])
# client.cancel_cog("project-a", job["id"])  # before atomic publication
```
Poll until `state` is complete, failed, or cancelled. A complete job returns
a new project library asset and manifest; no source or style is rewritten.
