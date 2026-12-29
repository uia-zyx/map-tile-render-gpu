# Tegola compatibility prototype (opt-in)

Tegola is a separate MIT-licensed Go MVT service. This prototype exports one explicit, authorized EPSG:3857 PostGIS connection with up to 16 basic vector layers into Tegola TOML and a MapLibre style JSON. It never replaces RustMap native PNG rendering, embedded SDK, source cache, raster/elevation processing, legends, labels or advanced symbolizers. No automatic server activation or database credentials are exported. The additional native Linux IPC generator implements the persistent no-HTTP path for the same cache.

## Running

1. Save a manifest matching `examples/tegola/manifest.json`, with the real schema/table/geometry names, explicit 2D type, same stable source identifier and your data-generation identifier. The example is illustrative; it does not point to a database you are authorized to use.
2. Run `python3 tools/export_tegola.py my-manifest.json ./tegola-export --base-url http://127.0.0.1:8080 --cache-maxzoom 14`. A new directory receives `tegola.toml`, `style.json` and frozen `export.json`.
3. Supply your own read-only `TEGOLA_PG_URI` (URI includes an appropriate bounded connection pool), and `TEGOLA_CACHE_PATH`, unique to that project/source/database/user authorization. Use a new source/data revision and distinct cache directory whenever a database, authorization or filter changes. Do not share the directory with unrelated users. Example **placeholders**: `postgresql://readonly:YOUR_PASSWORD@127.0.0.1:5432/maps?sslmode=verify-full&pool_max_conns=8`. Real credentials are environment-only.
4. Start Tegola v0.21.2 via `tegola serve --config=tegola-export/tegola.toml`. The output listens on loopback; protect any proxy/network exposure separately. The JSON is suitable for a MapLibre GL browser that can reach the authorized local endpoint.
5. Preseed the chosen region using Tegola's documented cache seed command. On a data update rebuild the revision or explicitly purge affected cache entries.

The exporter permits only basic fill, line and point paint, explicit scalar equality conditions, safe identifiers explicit typed scalar attribute allowlist (String, Number, Boolean) and no feature IDs. It rejects unsupported style/filter/source profiles instead of silently losing advanced semantics. The manifest includes a project/source/data-revision and frozen query contract; generated map/cache key changes with those, but not static paint. This is a local operator export prototype, not an automatic conversion of arbitrary project SQL or a new remotely callable API.

## Performance and compatibility

Tegola's `mvt_postgis` provider performs PostGIS MVT generation and file cache serves repeated requests. The MapLibre style has an explicit max source zoom (14 by default), so camera zoom 18/22 can reuse the parent PBF in the client. Tegola's cache max zoom by itself is **not** a guarantee that arbitrary server child-level requests reuse ancestor data or avoid SQL. Cache must be seeded/populated. MVT quantization/clipping can lose small buildings, narrow lines and original geometry at high zoom; style or attributes that depend on the high zoom source may also differ. Use RustMap's native lossless cache and PNG/SDK pipeline where fidelity matters. The generated style uses MapLibre's standard 512 CSS-pixel camera convention, not a proof of native PNG scale parity.

The validation uses the real pinned Tegola executable, read-only PostGIS, independently decoded PBF, warm disk cache and actual Chromium MapLibre overzoom. A native GPU speedup or worldwide performance is not claimed. A persistent local Tegola sidecar is preferable to a separate process per tile or an unsupported Go-to-Rust ABI coupling. Keep its credentials and cache authorization isolated.

References:
- [Official Tegola configuration](https://tegola.io/documentation/configuration/)
- [Official MVT PostGIS provider](https://github.com/go-spatial/tegola/blob/v0.21.2/mvtprovider/postgis/README.md)
- [Tegola cache seeding and purging](https://tegola.io/documentation/cache-seeding-and-purging/)
- [Tegola HTTP endpoints](https://tegola.io/documentation/http-endpoints/)
- [Tegola v0.21.2 release](https://github.com/go-spatial/tegola/releases/tag/v0.21.2), [MIT license](https://github.com/go-spatial/tegola/blob/v0.21.2/LICENSE.md)

## Native persistent cache generator (Linux prototype)

Build the separate pinned Go module `tools/tegola-ipc` using Go 1.23.4 and Tegola v0.21.2. The helper uses public provider/atlas/cache APIs directly. It accepts a generated immutable export and private Unix socket directory, not arbitrary remote config. Start one process per generation:

```sh
mkdir -m 700 ~/.cache/rms-tegola-ipc ~/.cache/rms-tegola-private
export TEGOLA_CACHE_PATH="$HOME/.cache/rms-tegola-private"
rms-tegola-ipc --export ./tegola-export --socket "$HOME/.cache/rms-tegola-ipc/generation.sock" --workers 4
```

The Unix socket accepts one bounded newline-delimited JSON request per connection, e.g. `{"z":22,"x":1280001,"y":1280001}`. Response identifies the actual cached ancestor XYZ/key, gzip byte count, SHA-256 and cache hit state. Rust PNG and MapLibre can read/serve the same file at the actual ancestor key; a child URL must not pretend its bytes were encoded at child z. Warm native readers bypass IPC entirely. One per-generation writer lock, bounded workers and per-key hashed lock coalesce identical fills; one fixed source generation uses immutable cache identity. Cache is the official Tegola file layout `<root>/<map>/<z>/<x>/<y>` without an extension; the official encoder produces gzip. The helper caps compressed/expanded data, validates gzip, rejects symlink/location anomalies and does not expose SQL, credential values or remote HTTP. Only Linux Unix sockets are implemented/test-targeted; Windows native helper portability is pending. Do not simultaneously run the HTTP Tegola writer or CLI seeder against the same live cache generation.

To change source/filter/required fields or data generation, produce a new export/map name, start its generator under a new socket, validate readiness and switch consumers atomically; retain the old immutable generation until all old requests have drained. A future Rust project lifecycle integration must coordinate this restart/switch; the prototype itself does not mutate live projects or automatically restart the renderer. The native PNG adapter and MapLibre same-byte read path require their own real tests and do not claim lossless MVT overzoom.
