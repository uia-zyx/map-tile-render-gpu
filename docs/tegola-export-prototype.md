# Native Tegola shared vector cache (validation prototype)

Tegola is the common MVT generator for a single vector cache intended for both
RustMap native PNG rendering and MapLibre. This isolated prototype does not
replace the currently working server path or activate itself in a saved project.

## Contract and limitations

- Tegola v0.21.2 (MIT) is built as a persistent local Go IPC helper using public
  provider/atlas/cache APIs. No Tegola HTTP process or one process per tile.
- The explicit local operator manifest binds one authorized, read-only
  EPSG:3857 PostGIS connection, 1–16 logical layers, frozen equality predicates,
  geometry type and selected scalar fields. SQL raw fragments, unsupported
  profiles, arbitrary credentials and unselected fields are not accepted.
- The compiler emits TOML with environment-only connection/cache settings,
  MapLibre JSON basic paint, and immutable `export.json`. Cache key includes
  source/data revision, exact SQL, selected fields, anchor and strict validation
  profile. Paint edits keep the same map identity.
- MVT at z14 is quantized and clipped, not original lossless geometry; at z22
  the extent4096 source grid represents roughly 16 CSS pixels. Fine structures
  can collapse. Labels, dashes, patterns and complex native symbols may differ
  when reconstructed from MVT. Native PNG must use supported decoded styles;
  unsupported MapLibre styles remain explicit, not silently discarded.
- Raster and hillshade are not Tegola vectors; they retain their native imagery
  processing. This is not a second vector cache.
- Linux/Docker Unix sockets only. Windows native SDK reader may work separately,
  but the IPC helper is **not** yet a verified Windows named-pipe implementation.

## Generate and run

Adapt `examples/tegola/manifest.json` to actual authorized source metadata.
Run `python3 tools/export_tegola.py my-manifest.json ./tegola-export --base-url http://127.0.0.1:8080 --cache-maxzoom 14`.
The URL is the future authorized RustMap PBF route; this helper does not bind it.
Use separate private cache and socket directories, unique for the database
authorization and project/source identity. Provide `TEGOLA_PG_URI` (read-only
connection with bounded pool and appropriate TLS) and `TEGOLA_CACHE_PATH`
through environment, never in the JSON/TOML. Build `tools/tegola-ipc` with
pinned Go1.23.4 and the exact go.mod/go.sum lock; launch:

```sh
mkdir -m 700 ~/.cache/rms-tegola-ipc ~/.cache/rms-tegola-private
export TEGOLA_CACHE_PATH="$HOME/.cache/rms-tegola-private"
rms-tegola-ipc --export ./tegola-export --socket "$HOME/.cache/rms-tegola-ipc/generation.sock" --workers 4
```

The authorized Rust native client validates every layer, selected attribute and
geometry before publication:

1. `prepare` with target XYZ returns a verified warm entry or staging token
   with actual ancestor XYZ, exact bytes SHA and generation-private staging key.
2. On prepare miss the Go helper calls Tegola once; duplicate requests share the
   pending token. Rust reads the bounded staging bytes, checks SHA and strict
   native MVT profile (all layers/attrs/geometry, exact consumer limits).
3. `commit` with token+SHA publishes the original official gzip cache tile at
   `<root>/<map>/<z>/<x>/<y>` and atomically renames a matching
   `.rms-proof.json` digest sidecar. Abort deletes only staging.
4. Rust PNG and MapLibre can read the exact same immutable verified cache
   bytes. Missing or mismatched proof means not published; never serve partial
   files. MapLibre requests the actual ancestor (source maxzoom14) and
   overzooms locally; don't mislabel parent geometry as child XYZ.

The helper has a generation writer flock plus keyed coalescing, a bounded
worker/connection queue, 2 MiB compressed and 8 MiB expanded byte limits,
16 staging tokens per generation and 32 per private root. Commit/abort duplicate
tokens are idempotent while their bounded receipt lives. Inactive generation
staging can be reclaimed under its lock; **committed** old tiles are never
deleted by this helper. Warm native proof reads bypass Go and SQL. Integrity
markers bind bytes and generation under private directory ownership, not a
claim of external cryptographic signatures.

A new data revision creates a new immutable map name and socket. The intended
project integration starts/validates the new generation, atomically switches new
requests, drains old readers, then stops the old helper; old committed bytes
remain available to in-flight readers. Automatic project compilation/activation
is an additional server-lifecycle task, not implemented by this CLI.

## Validation

The combined fixture must use actual read-only PostGIS, the native Go producer,
strict Rust validation/commit, the same native PNG renderer and actual Chromium
MapLibre from identical proof-verified gzip bytes. It checks coalesced source
query, z18/z22 parent identity, native PNG pixels, MapLibre pixels, warm/restart
SQL0, generation retention and real over-feature-budget rejection without proof.
No worldwide benchmark or physical GPU throughput claim.

References:
- [Official Tegola config](https://tegola.io/documentation/configuration/)
- [Official PostGIS MVT provider](https://github.com/go-spatial/tegola/blob/v0.21.2/mvtprovider/postgis/README.md)
- [Official Tegola map encoder](https://github.com/go-spatial/tegola/blob/v0.21.2/atlas/map.go)
- [Official file cache](https://github.com/go-spatial/tegola/blob/v0.21.2/cache/file/file.go)
- [Tegola MIT license](https://github.com/go-spatial/tegola/blob/v0.21.2/LICENSE.md)

## Sparse physical detail tier (one cache)

The logical region zoom is 14 for inventory and bounded preparation. It is not a promise that a z14 MVT preserves high-zoom geometry. Set the project physical maxzoom to 18, 19, 20 or 22 explicitly; only viewed actual XYZ tiles are generated in the same immutable map/cache. Below or at that cap, requests use their actual XYZ; above it, both native PNG and MapLibre use the exact physical ancestor. MapLibre source maxzoom must equal the selected physical cap. Do not serve a parent under a child XYZ. The generation manifest binds both logical region and physical maxzoom.

The comparative diagnostic checks 256 z22 child requests within one z18 tile (one small window inside a logical z14 region), with a 60,001-row dense source, eight concurrent callers, actual SQL, file/proof writes, read times and native PNG samples. Higher caps trade more cold physical keys for finer detail; this does not establish lossless labels/lines or a whole-region throughput claim.

## Managed Linux lifecycle (explicit approximate preview)

The existing single Compose image includes the pinned Go helper. Set
`MAP_TEGOLA_ACTIVATION=1` (operator only; default disabled); the entrypoint
creates private directories within the mounted cache volume. `MAP_TEGOLA_HELPER_WORKERS`
(1–8, default 4) and `MAP_TEGOLA_MAX_WORKERS` (1–8, default 4) bound each
persistent worker and the number of resident generations. Never expose activation
as public-viewer access. A configured external source needs an explicit immutable
external data revision policy and authorized public scalar-field selection.

`POST /api/projects/<slug>/tegola/activate` accepts the exact saved revision,
`cache_maxzoom` 14–22, `probe: [z,x,y]` (or saved viewport),
`allow_quantized_preview: true`, and optional `offline_only: true`. It compiles
an immutable private bundle, starts or reuses the bounded Unix IPC helper,
validates a real tile and only then atomically switches the active pointer.
The response reports readiness for one tile, not a fully seeded world. Bad
configuration leaves the existing pointer untouched. Once active, unavailable
vectors fail closed, never use a second vector cache. Paint-only edits with
identical source/filter/field requirements rebind the saved style revision and
reuse existing bytes. Source/selection changes require explicit new activation.
Warm verified cache access needs no helper; a real cold miss can restart its
persistent helper once, unless offline-only. Previous exact generations and
committed cache files are preserved; retired managed workers stop after a
bounded grace interval. Windows supports ready-cache reads, not this Linux
worker manager. The explicit approximate-preview gate remains mandatory:
quantized source detail and full-path dash/label fidelity are not lossless.

### Native managed style properties and overview source schedules

The compiler projects only authorized scalar attributes. Attested managed Flex
OSM sources can expose selected `tags.<key>` scalars in standard MVT, while the
native reader restores the original nested tags and SQL NULL-versus-absent
property semantics using immutable manifest metadata. Unknown attributes,
unused values and corrupt/duplicate feature keys remain rejected; PostGIS may
register an authorized key whose values were all SQL NULL. External sources
still require explicit scalar-field authorization and do not inherit managed
nested-tag permissions.

Managed homogeneous EPSG:3857 overview layers with visible maximum zoom at or
below the physical cache cap retain their existing per-output-zoom source
simplification and safe original-geometry extent threshold. The compiler
freezes the exact numeric schedule into `CASE !Z!` SQL and the source generation
identity. Paint-only edits can reuse bytes only when this schedule is identical;
source simplification is never applied using a different overzoom ancestor.
Complete geometry, label/dash phase and collision neighborhood limitations
remain explicit in `native_fidelity_issues` and unsupported plan entries.

The persistent producer registry is a bounded idle LRU. An active project's
idle owned helper may retire to admit another project without deleting any
verified cache file or active pointer. Each cold flight holds an RAII producer
lease through native validation and atomic publication, so neither eviction nor
old-generation retirement can interrupt an in-flight build. Warm reads never
request this lease; a later cold miss starts at most one controlled helper per
generation. All-busy capacity fails closed rather than oversubscribing.
