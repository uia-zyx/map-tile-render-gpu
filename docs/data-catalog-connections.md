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
