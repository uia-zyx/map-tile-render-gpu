# Native configured vector MBTiles reader

Configured local .mbtiles archives now use the system SQLite library and the
pinned GeoZero-generated Prost MVT message decoder inside Rust. The earlier
Python helper remains a test oracle only. There is no per-tile Python process,
temporary vector file or GeoJSON text round trip.

Scope:
- Indexed SQLite MBTiles with the two ordinary metadata and tiles tables;
  a unique full (zoom_level, tile_column, tile_row) key is mandatory.
- Metadata format=pbf, scheme=tms (default) or explicit scheme=xyz.
- Local read-only, journal sidecars rejected; file identity checked before and
  after leased access. Replacing an archive with a different schema or
  attribute/zoom contract requires explicit config reload. Never edit in place
  while rendering.
- Compressed and raw MVT; single gzip member only. Up to 2 MiB stored tile,
  8 MiB decompressed tile, 64 named layers, 20,000 features, 250,000 vertices,
  bounded selected scalar properties and standard Point/LineString/Polygon/
  multi-geometry semantics with holes. Global wrap buffers, malformed commands,
  unsupported values and invalid indexes fail closed, not partial success.
- Native encoded zooms only. There is no implicit overzoom, cross-tile label
  synchronization, full-world snapshot or MBTiles write capability.
- Pool has at most 16 active and 16 idle exclusive read-only SQLite handles,
  2 MiB page cache per handle and no mmap. File and scan budgets remain
  explicit. Source decoded geometry is passed directly to the existing renderer.
- Docker installs libsqlite3-0; non-container deployments need a compatible
  thread-safe system SQLite 3.31 <= version < 4. Linux runtime tested; the
  Windows/macOS optional system library names are not platform certification.

## Measured diagnostic

GitHub Actions run 52498302220, same tiny controlled MVT archive and selected
attributes, two fresh process runs, 8 requests per worker. These are isolated
SQLite + tile decoding timings including the prior Python process and old
JSON round trip, **not end-to-end rendering or planet-scale results**.

| Parallel readers | Prior p95 ms | Native p95 ms | Prior total CPU ms | Native total CPU ms |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 46.074 | 0.323 | 367.778 | 2.671 |
| 2 | 53.881 | 0.538 | 754.066 | 5.645 |
| 4 | 65.832 | 0.672 | 2008.642 | 12.648 |
| 8 | 185.025 | 1.238 | 4239.572 | 22.816 |

Fresh process repeat at eight readers: p95 175.714 → 1.529 ms, same geometry
and selected property oracle, malformed commands, tags, ring winding, trailing
gzip data and unsafe schemas rejected. Actual existing native raster fixture
also passed points, lines, polygon holes, filters, live style edits and
WMS/XYZ composite equality. Production smoke additionally compares full 256px
RGBA against the previous helper's local vector data and explicit XYZ storage,
and observes actual native server process executions with strace.
