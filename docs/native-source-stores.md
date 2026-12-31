# Optional ClickHouse and GeoParquet source stores

PostGIS remains the default and the only supported source of the
managed Tegola vector generation. These optional adapters read original
OSM-derived features (not rendered tile caches) through the same RustMap
Scene pipeline. Configured native layers participate in PNG, WMS and
compatible geometry/aggregate MVT, feature hit inspection and 3D rendering.
They do not support the PostgreSQL catalog, arbitrary saved SQL, native
attribute pagination, managed Tegola generation or its offline MBTiles
export parity. Existing PostGIS configuration and rendering are unchanged.

Example configured layers (operator-controlled configuration only):

```json
{
  "id": "roads", "title": "Roads", "kind": "clickhouse",
  "dsn_env": "MAP_CLICKHOUSE_URL", "table": "rms_revision.line",
  "source_store": {
    "revision": "revision",
    "user_env": "MAP_CLICKHOUSE_READ_USER",
    "password_env": "MAP_CLICKHOUSE_READ_PASSWORD",
    "filter": {"op":"eq","column":"kind","value":"road"}
  },
  "style": {"stroke":[0.4,0.3,0.2,1.0],"width":1.5}
}
```

GeoParquet uses `kind: "geoparquet"`, a local `path` (file or family
directory) and the same `source_store.revision` / optional typed filter.
Do not add `dsn_env`, credentials or table name in this profile.

## Native source schema

Each point, line or polygon family uses the following shared original
feature row schema (not individual generated tiles):

* `feature_id` unique stable UTF-8 string.
* `geometry_wkb` complete 2D ISO WKB, EPSG:4326 longitude/latitude;
  ClickHouse String, GeoParquet primary WKB binary column.
* `xmin,ymin,xmax,ymax` finite Float64 feature envelope in the same CRS.
* `properties_json` UTF-8 JSON object containing original and derived tags.

GeoParquet directories use immutable flat files named
`part-z08-x00133-y00190-000000.parquet`, where the cell is the
deepest **equirectangular northward** home cell containing the complete
feature envelope. Cross-cell features remain in their parent. All
intersecting home cells including ancestors are considered for a
query; geometry is never clipped or duplicated in source storage.
The directory inventory is bounded to 200,000 shards; at most 1,024
intersecting shards are admitted per query. A single physical parquet
file is also supported. Directory and selected file metadata are
verified before and after each query. Publishing a new immutable
generation requires a new revision and configuration activation.

DuckDB reads only the authorized file list and selected columns, with
envelope predicates eligible for Parquet pushdown and exact
`ST_Intersects` against the requested bounds. ClickHouse uses
parameterized envelope predicates and checked **RowBinary** raw WKB;
the Rust decoder performs exact planar rectangle intersection,
including polygon holes, after conservative candidate pruning.
Both keep complete geometry and attributes, reject duplicate identities,
and perform feature-zoom and typed saved-predicate validation. Filters are
structured scalar predicates only (boolean/string/number equality, ranges,
null, AND/OR), not arbitrary SQL. Numeric filters outside exact Float64
integer range fail; unsupported dotted zoom property pushdown is evaluated
locally using literal-key precedence. No raw operator SQL is executed.

## Read-only ClickHouse and DuckDB runtime

`MAP_CLICKHOUSE_URL` is a configured HTTP(S) origin with no URL userinfo,
query or fragment. Credentials are separate environment variables;
redirects are disabled. The optional explicit reader must be a dedicated
SELECT-only account. The adapter verifies its `readonly` mode before the
first data query. Readonly=2 permits per-request settings while still
forbidding data writes; readonly=1 is admitted only after the finite
server-profile limits are verified:

`max_execution_time=12`, `max_result_rows=20001`,
`max_result_bytes=33554432`, `max_rows_to_read=20000000`,
`max_bytes_to_read=2147483648`, `max_memory_usage=536870912`;
result/read/timeout overflow modes must be `throw`. No privileged
account fallback occurs. An unauthenticated configured local/default
endpoint is queried with explicit request readonly=1 and the same caps.

The GeoParquet worker uses the installed official Python DuckDB package
and signed Spatial extension (tested 1.4.3). Configure the interpreter
via `MAP_DUCKDB_PYTHON` if needed and the preinstalled signed extension
via `MAP_DUCKDB_SPATIAL_EXTENSION` (absolute file path named
`spatial.duckdb_extension`). Otherwise `LOAD spatial` uses the ordinary
installed extension directory. No runtime network downloads or automatic
extension installation. Two bounded persistent workers reuse in-memory
DuckDB connections; a timeout/cancellation or failed response destroys
the worker before another request can use it. Worker query input is
generated from validated structured predicates and authorized local file
lists, not a caller-supplied SQL string. It accesses no remote Parquet.

## Limits, revisions and caching

Per query: 20,000 candidate rows, 32 MiB bounded wire (including chunked
responses), 250,000 decoded vertices, a conservative decoded-memory budget,
15 s client/process deadline, no truncated/partial results. Dense broad
views may fail with an explicit feature/byte-budget diagnostic; use a
smaller viewport or a separately prepared overview source. The raw
world-scale store can be large because no entire feature dataset is
loaded into renderer RAM, but the prototype is **not a measured 1 TB
production benchmark**.

Initial native stores use explicitly reported `source_access:
direct-uncached` and an immutable source revision. They do not reuse
legacy final PNG or 3D cache entries; no false Tegola compatibility or
unverified cache hit is advertised. Versioned native-source generated
cache/export support is a separate future integration.

Primary API references:
* DuckDB Spatial functions:
  https://duckdb.org/docs/stable/core_extensions/spatial/functions
* DuckDB Parquet filter pushdown:
  https://duckdb.org/docs/stable/data/parquet/overview
* ClickHouse HTTP protocol:
  https://clickhouse.com/docs/concepts/features/connect-to-clickhouse/protocols/http
* ClickHouse query complexity limits:
  https://clickhouse.com/docs/concepts/features/configuration/settings/query-complexity

## Native verification

A complete native Rust server was built and run against both finalized
actual Monaco OSM-derived source generations (37 native layers each).
The direct native adapters produced identical complete decoded geometry
and properties for the same source bounds: 2,194 points, 2,161 lines
and 1,176 polygons. String, numeric and null typed predicates matched;
the dedicated readonly=2 and fixed-caps readonly=1 ClickHouse readers
both passed. Inserting a row through the reader was refused.

The actual HTTP renderer proved identical output bytes on the two stores:

| Actual HTTP request at z16/34120/23896 | Bytes | SHA-256 |
| --- | ---: | --- |
| Building PNG | 7,922 | `bb722e994afc63767a0472c6b9c531d44a7e57fb4187776dad66a63506779716` |
| Green geometry PBF (52 decoded features) | 1,987 | `28aae1ff2aa8cf1f93b6ea2aaf9ab6102a9be3691c959f486e5667615ae82354` |
| CPU-reference 3D PNG, buildings + roads | 12,122 | `a8048ab59dd48b0ffea081121ced6b07d7dd31a65a31634a87673c32b83c4fc9` |
| Project inherited filter absent name, empty PNG | 1,941 | `16b401bb1030ff0962875a2f9f21b45a7ee340a537b584b5afb9cb5074e34` |

The repeated native source PNG was deterministic. A disposable project
was created from configured aliases, activated with an inherited
predicate, and the expected empty tile rendered from each store.
The 3D response reported CPU-reference, not a fake GPU or cache hit.
These are fixture results, not a universal throughput benchmark.

For an already running authorized disposable test server, reproduce
the HTTP checks using:

```sh
python tools/native_source_fixture_smoke.py --base http://127.0.0.1:8082 \
  --output proof --label geoparquet --project-slug native-source-fixture-a
```

Use a fresh disposable project slug on each run. The script creates and
edits that test project; never point it at a production project. It
decodes PBF feature geometry counts and validates PNG pixels and native
3D headers, rather than only testing HTTP status. For a different test
region/config, use the tile/layer flags and expected native layer count.
