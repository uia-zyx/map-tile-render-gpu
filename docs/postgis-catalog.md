# Read-only PostGIS catalog and filtered layer hierarchy

This feature is optional. Existing configurations and flat `GET /layers`, tile and WMS endpoints remain unchanged. No client-supplied DSN, raw SQL, path, connection credentials, DDL, or write operation is accepted.

## Server configuration

`config.catalog.example.json` is an example, not the default deployment. Configure a dedicated **read-only** PostgreSQL role on a trusted private network; grant schema USAGE, table SELECT and normal PostGIS metadata access only. The existing `NoTls` adapter is not appropriate for remote/public database connections. Do not expose the HTTP catalog publicly without application-level access controls appropriate for the datasets. Configured titles, table identifiers, column metadata and group filter values are visible to clients, so do not put secrets in them.

- `catalog.sources[]`: fixed server-owned alias (`id`, `title`), environment variable name `dsn_env`, explicit `tables[]` allowlist (`id`, `schema`, `table`, `geometry_column`). No database-wide scanning, no arbitrary schema selection.
- `catalog.trees[]` binds one root to an allowlisted `source_id` + `table_id`. A `group` has `id`, `title`, optional typed `filter` and `children`. A `layer` references an existing **flat PostGIS layer id**; its style/opacity/visibility/zoom range remain in `layers`. An optional leaf filter is ANDed with every ancestor filter. Multiple styled leaves can use the same relation with different filters.
- Catalog-backed `layers[]` entries of kind `postgis` omit legacy `dsn_env`, `table`, `geometry_column`, `path`; the tree supplies them. A duplicated connection configuration, missing leaf, wrong layer kind, duplicate group/leaf id and excessive nesting are rejected at startup. Legacy layers with their original DSN-env/table/geometry options still work and do not implicitly expose discovery metadata.
- Identifier syntax: ASCII letters/underscore followed by letters/digits/underscore, max 63 bytes. Nonconforming existing column names are returned as unsupported rather than interpolated. Object ids use ASCII alphanumeric/underscore/hyphen, max 80 bytes.

## HTTP

- `GET /api/catalog`: `{sources,trees}`. Sources include safe aliases and allowlisted table references; no DSN, credentials or environment variable names. An empty catalog yields both arrays empty.
- `GET /api/catalog/{source_id}/{table_id}`: `{id,schema,table,geometry_column,geometry_type,srid,columns:[{name,pg_type,kind,nullable,operators}]}`. Queries only the selected allowed base/partitioned table or materialized view, requires SELECT privilege and registered positive-SRID geometry. Unsupported column types remain visible, with `operators:[]`.
- `POST /api/catalog/{source_id}/{table_id}/query-preview` with JSON `{"filter":{"op":"and","children":[{"op":"eq","column":"status","value":"open"},{"op":"gte","column":"priority","value":2}]},"limit":100}`. Returns `{"sql":"SELECT t.* FROM ... WHERE ... LIMIT $3::bigint","parameters":[{"index":1,"type":"text"},{"index":2,"type":"bigint"},{"index":3,"type":"bigint","role":"limit"}],"limit":100,"executed":false}`. The result is a diagnostic **template**, not executable SQL with user values. Only metadata is read; the preview never runs the generated SELECT against data. Request values are not echoed. No SQL submission endpoint exists.
- Unknown alias/table: 404; invalid filter/limit: 400 (invalid JSON schema: 422); bounded connection/metadata failures and busy: 503 with generic message.

Filter operations: `and`, `or`, `eq`, `ne`, `lt`, `lte`, `gt`, `gte`, `is_null`, `is_not_null`. Integer and number support comparisons, boolean/text/UUID equality and null operators. Date/time, geometry, arrays, user-defined/custom types and unsafe identifiers are discoverable but not directly filterable. Values must be correctly typed JSON scalars; use `is_null` rather than `eq:null`. Text/UUID values are bound parameters, not string-interpolated. The decimal `numeric` parameter uses a validated JSON number bound as text then cast; if arbitrary high-precision decimal literals are required, add an explicit precision-preserving input type in a follow-up. There is deliberately no wildcard pattern, raw SQL, subquery, function/expression or client-controlled identifier outside discovered columns.

Example filter:

```json
{"op":"or","children":[{"op":"eq","column":"kind","value":"park"},{"op":"is_null","column":"kind"}]}
```

Metadata uses read-only transactions, bounded connection and query time, `search_path=pg_catalog,public`, statement/lock/idle timeouts, max four concurrent metadata operations, max 16 sources, 64 tables, 256 columns, 128 tree nodes, depth 8, max 64 filter nodes, string values ≤512 bytes and preview limit 1–1000. Query preview body is capped at 32 KiB. Only configured relation names and validated existing columns are interpolated as quoted identifiers. The tile adapter binds filter values after its eight existing bbox/SRID/limit parameters, preserves indexed spatial filtering, existing feature/byte budgets and read-only transaction. Strict metadata is rechecked in that same transaction; an unavailable/changed column fails closed, not an unfiltered fallback.

## Verification

Unit fixtures exercise hierarchy inheritance, unknown/duplicate aliases, identifier injection, string value SQL injection, type and operator mismatch, bounded nested filters, SQL parameter offsets, preview no-execution, HTTP body limits, and absence of connection variable names in the catalog response. Optional live tests only use `MAP_TILE_TEST_POSTGIS_DSN` on the disposable CI fixture `map_tile_test.places(id text,geom geometry(Point,3857))`; no tests create or modify real datasets. The real fixture tests validate discovered type/SRID and assert that a bound injected-string filter returns no matches.
