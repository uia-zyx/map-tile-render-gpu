# RustMap Studio Python SDK (0.1.0)

This package is a typed **HTTP client**, not a local Python render engine.
Start RustMap Studio first, then install from the repository:

```sh
python -m pip install ./sdk/python
```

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
OAuth, native Python bindings, and registry publication are not provided here.

**Русский:** клиент обращается к уже запущенному серверу. Он не запускает
рендер внутри Python, не управляет БД напрямую и не сохраняет ключи.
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
