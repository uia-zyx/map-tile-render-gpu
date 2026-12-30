# Database catalog and project files

The Data workspace lists configured database aliases and their allowlisted
tables, independently of the current project. Use **Check all connections**
or probe one connection. The server distinguishes unavailable database,
missing configured environment variable, unavailable table/geometry/CRS,
busy and unchecked states. One failed source does not prevent other
connections from being inspected. A successful table probe shows the actual
geometry type and SRID; choosing it fills the project source form. Save the
project data, then add a layer using that source.

## Multiple PostGIS databases

The server supports up to 16 independently configured DSNs and 64 tables
across them. A project may use more than one database simultaneously,
including identical table aliases in separate connections.

In the server configuration add, e.g.:

```json
{
  "renderer": "auto",
  "catalog": {
    "sources": [
      {
        "id": "cadastre",
        "title": "Cadastre",
        "dsn_env": "MAP_CADASTRE_READ_DSN",
        "tables": [
          {"id":"parcels","schema":"geo","table":"parcels","geometry_column":"geom"}
        ]
      },
      {
        "id": "transport",
        "title": "Transport",
        "dsn_env": "MAP_TRANSPORT_READ_DSN",
        "tables": [
          {"id":"roads","schema":"public","table":"roads","geometry_column":"geometry"}
        ]
      }
    ]
  },
  "layers": []
}
```

Supply the two DSNs as private environment variables to the renderer
(e.g. its trusted Compose env_file). Use independent credentials with
only database CONNECT, schema USAGE, table SELECT and the required PostGIS
read privileges. Prefer a dedicated reader with default_transaction_read_only
enabled. Do not give the renderer a superuser or schema owner. Network
allowlisting and TLS are operator configuration, not browser-supplied values.

The UI never returns or stores DSN names, connection passwords, host/port,
nor lets the caller supply arbitrary SQL/URL or provision credentials.
The query mode reported by the status endpoint means the probe is read-only,
not a certification of all database-role grants. Status probes are disabled
in public viewer mode, bounded to eight seconds across one connection and
its table metadata, and share the existing four metadata permits. The UI
probes at most two aliases concurrently and requires an explicit action.

GET /api/catalog lists only public aliases, titles and permitted tables.
GET /api/catalog/connections/{source_id}/status returns sanitized per-alias
and per-table states; it never includes PostgreSQL error text or credentials.
Existing metadata and parameterized query-preview routes are unchanged.

## Upload vector and imagery files

Data → Add data → Upload file to library:

- GeoJSON: WGS 84, up to 8 MiB.
- Vector GeoPackage: one explicit selected vector table, source input up
  to 32 MiB. Inspect first, choose a layer with declared EPSG, then import.
  A multi-layer container can be used repeatedly, one selected layer each
  time. Raster/tile and nonvector GeoPackage tables are not imported.
- Shapefile ZIP: one or more flat layer sets (.shp, .shx, .dbf, .prj, optional .cpg), one selected layer per import, archive and aggregate expanded size up to 32 MiB. No paths, links, duplicate aliases, encryption, or auxiliary formats. A recognized EPSG CRS and declared 2D geometry are required.
- FlatGeobuf (.fgb): one selected local vector layer, declared 2D geometry, recognized EPSG, up to 32 MiB. The same 8 MiB normalized and geometry limits apply.
- Georeferenced 8-bit GeoTIFF: up to 32 MiB. Unreferenced PNG/JPEG cannot
  be positioned automatically or given invented coordinates; first
  georeference the imagery as a real GeoTIFF.
- Numeric elevation GeoTIFF: use Project terrain from DEM, not ordinary
  image import; existing explicit metre/no-data validation and limits apply.

GeoPackage inspection verifies physical SQLite/GPKG magic and opens an
immutable read-only copy; extension loading, attached DBs and trusted
schema are disabled. Nonphysical/view/generated-column/unsupported
virtual module and external projection references are rejected. Only
supported vector geometries and explicit EPSG declarations are offered.
Conversion uses GDAL OpenEx limited to the GPKG driver with read-only
vector access and checks the actual layer CRS against the declared EPSG.
It uses the classic iterator (including null geometry), then normalizes
the selected layer to RFC7946 WGS84 GeoJSON; the original container is
not persisted. Native input, child CPU/memory/time, geometry positions,
feature and normalized-byte limits apply. The selected layer, source CRS
and SHA256 of the supplied container are recorded in the normalized
asset provenance. Nothing automatically activates a file as a layer.

The regression suite exercises actual Debian GDAL conversion, malicious
SQLite schemas, CRS/geometry failures, null-geometry feature counts,
normalized byte limits, project isolation, restart, and rendering. The
database fixture runs two independent PostGIS instances, missing and
unavailable aliases, a missing table, and actual native map XYZ/WMS
composition with distinct data from both databases plus the selected
GeoPackage vector.

The file inspection catalog now exposes declared field names, native types and nullable flags, without any feature-row scan. The Data upload dialog offers a searchable list of the selected layer's fields. Local file upload is the existing native GeoJSON path; it is not automatically a Tegola data provider. To render it through Tegola, register it in the authorized PostGIS catalog (see the operator import guide when configured).

## Prepare local vector files for the one Tegola cache

The pinned RustMap worker uses Tegola's PostGIS MVT provider. Upstream also
has a standard GeoPackage provider, but an MVT provider cannot be mixed
with standard providers in one map. There is no direct Shapefile driver
in this worker. For a common PNG/PBF map, import original file geometries
through the existing GDAL/OGR adapter into the same authorized PostGIS
catalog, rather than maintaining a second file tile producer.

**One-time operator setup.** Provision a non-superuser writer with CREATE
only in a dedicated schema and a separate read-only renderer role. Do not
reuse the regional importer administrator password or expose the writer
to the renderer. Example, executed by the database operator in the
existing database (replace the login passwords outside Git):

```sql
CREATE ROLE map_vector_writer LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE;
CREATE ROLE map_reader LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE;
ALTER ROLE map_reader SET default_transaction_read_only=on;
CREATE SCHEMA rms_vector_import AUTHORIZATION map_vector_writer;
```

Set each login password using the operator's secure provisioning
workflow; supply `MAP_VECTOR_WRITER_PASSWORD` for the one-shot importer
only, and `MAP_VECTOR_READ_DSN` for rendering only. The reader must not
inherit writer permissions or have CREATE in the import schema.

From `examples`, place selected source files in `store/vector`, create
`store/file-catalog` as your writable bundle parent, and discover:

```sh
docker compose --project-directory . -f import/compose.yml --profile files run --rm --build file-importer \
  --input /files/survey.zip --input /files/sites.gpkg
```

The same command supports `.fgb` and homogeneous RFC7946 `.geojson`
inputs. A ZIP must contain flat shapefile sidecar sets; no arbitrary
archive paths. Discovery prints actual declared layer/field/CRS
metadata, safe column aliases and deterministic layer IDs, and does not
connect to PostgreSQL. Unsupported CRS, dimensions, geometry families
or attributes fail with a diagnostic; no automatic guesses or lossy
attribute conversions. Use `--layer` with a single input to select one
named layer.

With the writer configured, add `--execute --bundle-dir /catalog/current`
to create immutable indexed PostGIS tables and a new credential-free
configuration bundle. To expose specific fields in browser MVT,
explicitly add `--expose LAYER_ID:COLUMN` for each one (up to 32 per layer);
all declared scalar fields remain discoverable for conditions by the
authorized operator. Column aliases preserve a stable mapping for
non-ASCII, reserved or otherwise unsupported identifiers, recorded in
the manifest. The importer preserves source NDR WKB and typed properties
before PostgreSQL transforms geometry into registered 2D EPSG:3857;
single/multi linear and polygonal forms use a homogeneous multi-geometry
typmod. It does not simplify or round geometry through GeoJSON. Files
are opened read-only, sizes/features/vertices bounded. An identical
immutable revision can be registered idempotently; new content creates
new tables and a new source revision. The renderer never imports or
updates them. Do not manually mutate registered source tables; create
a new revision instead.

For a standalone non-OSM project, start the usual example renderer with
its explicit file catalog override, not alongside another renderer on
the same port/store:

```sh
docker compose --project-directory . -f compose.yml -f config/compose.files.yml up -d --build renderer
```

The generated `current/config.json` supplies the source catalog and
`current/renderer.env` supplies the compiled source revision and
explicit field policy. In Data, choose its registered tables, create
layers and filters, save and prepare/activate Tegola. The bundle's
`project.json` is an optional draft with neutral style for each actual
layer; it is not automatically published as a user project. This is one
PostGIS connection and one generated Tegola source cache, not a way to
mix unrelated DSNs or managed OSM and external source scopes in one
Tegola generation. Existing regional Compose startup and local-file
native preview are unchanged.

The registered PostGIS field browser shows actual searchable field names,
types, NULL flags, and an explicit on-demand sample of at most 20 rows
with 256 display characters per cell. Samples are not distinct values or
an authoritative enumeration. The request names one allowed scalar
column and is read-only, with existing query/connection/metadata limits;
no automatic query or whole-table DISTINCT, no public viewer sample
access. Values shown as strings are display-only and do not bypass the
typed filter editor (including integer precision and NULL rules).
