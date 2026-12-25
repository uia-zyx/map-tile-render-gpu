# Persistent projects and style library

Project storage is opt-in. Set `MAP_PROJECTS_DIR` to an absolute, private,
server-owned writable directory (in Compose, mount a persistent volume at
`/app/projects`). Disabled storage appears honestly in the status route.
The legacy storage API stores named style JSON and an editable project draft; neither
operation changes active render configuration. Explicit activation under the new
project API is described below. The directory is **not** a
static web root. No upload/download of arbitrary files, no secret values, no
client-selected DB connections, no raw SQL, and no shell execution are offered.

The renderer currently uses an operator-trusted deployment boundary: keep it
on a private network or behind an authenticated reverse proxy. Project names
are organizational IDs, not account/tenant isolation. Only the server and
trusted administrator should be able to modify the mounted directories.
Concurrent unsafe local modification (e.g. swapping directory symlinks after
validation) is not a supported threat model. The API itself checks safe IDs
and relative names, rejects symlink reads/writes/traversal, caps scans, input,
nodes, and concurrent operations, and writes via same-directory atomic rename.

## Disk layout

```
/app/projects/
  example/
    draft.json     # saved draft; not rendered
    active.json    # explicit active snapshot, rendered by /api/projects/...
    styles/
      park.json
      road.json
    assets/
      data/    # operator places known supported dataset files here
      images/  # images/rasters metadata
      config/  # JSON metadata only; not executable server config
```

Project/style IDs match `[A-Za-z0-9_-]{1,80}`, with reserved project ID `status` excluded, and localized display titles
up to 256 UTF-8 bytes. Asset filenames are bounded safe ASCII path components,
maximum six components (including data/images/config), whitelisted file
extensions, no leading dots or backslashes, no symbolic links. Listing returns
only relative path and file byte size, never contents or full local paths.
No user-created directories on GET. A successful PUT style creates a project
implicitly; an asset-backed draft can only reference already-present assets
placed in the project's assets directory by an operator or imported through the active project API.

## API

- `GET /projects/status` → `{"enabled":true,"draft_only":true,"uploads":false,"live_reload":false}`.
- `GET /projects` → `{"projects":[{"id":"example","title":"Карта","has_draft":true}]}`.
- `GET /projects/{id}/styles` → `{"styles":[{"id":"road","title":"Дороги"}]}`.
- `PUT /projects/{id}/styles/{name}` body
  `{"title":"Дороги","style":{"stroke":[1,0.9,0.6,1],"width":2,"casing":{"color":[0.5,0.3,0.1,1],"width":4}}}`.
  A GET to the same URL returns `{"id":"road","title":"Дороги","style":{...}}`;
  PUT returns the same saved object.
- `GET /projects/{id}` → `{"id":"example","draft":{...},"applied":false}`;
  `draft` is null until saved.
- `PUT /projects/{id}/draft`: complete typed draft below; response returns
  saved draft and `applied:false`, never changes renderer configuration.
- `GET /projects/{id}/assets` →
  `{"assets":[{"path":"data/roads.geojson","size_bytes":1234}]}`.

There is a 256 KiB request/document cap, 128 projects, 128 styles per project,
128 sources, 128 layer/group nodes up to eight levels, 512 listed assets and
4096 scanned directory entries per request. Four concurrent storage tasks
maximum; exceeding returns a bounded error. Invalid styles cannot overwrite a
valid template. Persisted files survive normal process restart.
Existing label, dash, casing, symbol, hatch style schema and validation apply.

## Example draft for later operator review

```json
{
  "title": "Северный район",
  "view": {"lon": 37.6, "lat": 55.75, "zoom": 13},
  "sources": [
    {"kind": "asset", "id": "parks", "path": "data/parks.geojson"},
    {"kind": "catalog", "id": "transport", "source_id": "gis", "table_id": "roads"}
  ],
  "nodes": [
    {
      "kind": "group",
      "id": "roads",
      "title": "Дороги",
      "children": [
        {
          "kind": "layer", "id": "major", "title": "Основные дороги",
          "source_id": "transport",
          "filter": {"op": "eq", "column": "class", "value": "primary"},
          "style": {"width": 3, "stroke": [1, 0.9, 0.6, 1],
            "casing": {"width": 5, "color": [0.5, 0.3, 0.1, 1]}}
        }
      ]
    },
    {
      "kind": "layer", "id": "green", "title": "Парки", "source_id": "parks",
      "style": {"fill": [0.7, 0.8, 0.6, 1],
        "hatch": {"color": [0.2, 0.5, 0.2, 0.5], "spacing": 12, "width": 1, "angle": 45}}
    }
  ]
}
```

Catalog aliases and filter identifiers are syntactically validated when
saving a draft; no data query occurs. Active configuration has a separate
explicit API. Current source types are:
- configured: immutable operator layer alias, with its source and original
  range of permitted zooms retained, and any original catalog filters preserved;
- catalog: server allowlisted source/table aliases, resolved to a typed,
  read-only parameterized query at render time. Filter column/type checks are
  performed against that table by the renderer before querying the data;
- asset: operator-installed project-local `data/*.geojson` only, decoded
  directly and bounded to 8 MiB total per active project. Other supported
  draft asset extensions are not yet renderable in this scope. Unsupported
  filters (local GeoJSON, legacy non-catalog sources) are explicitly rejected.

## Active project API

- `GET /api/projects`: enabled and array of active project IDs/titles.
- `POST /api/projects/{slug}` body
  `{"title":"Map","clone_configured":true}`: create a new project (409 if
  active already exists), seeded with independent settings over immutable
  configured server sources; false creates an empty project.
- `GET /api/projects/{slug}`: returns `{"id":slug,"active":{...},"applied":true}`.
- `PUT /api/projects/{slug}`: send the active document directly (not wrapper);
  build and validate the snapshot, atomically persist active.json, then replace
  the resident render snapshot. Unsupported assets/filters/unknown aliases
  do not replace an existing active project.
- `/api/projects/{slug}/{healthz,layers,sources,assets,styles,draft}`: project
  metadata. Asset listing exposes only path and size; style/draft storage does not activate.
- `POST /api/projects/{slug}/assets/import?name=parks.geojson` with raw
  `application/octet-stream` bytes imports a verified file into that active
  project; it does not activate a layer. See [dataset library](PROJECT_DATASETS.md).
- `/api/projects/{slug}/tiles/{layer}/{z}/{x}/{y}.png`, `/wms`, and
  `/exports/xyz` (including capabilities/download): actual scoped rendering.
  WMS capabilities advertise the correct project URL; project PNG responses
  are no-store, while server tile cache is private to the snapshot.

The project runtime has at most four resident snapshots and a 64-tile
LRU per snapshot. Immutable configured geometry, GPU device, and global
render/WMS/ZIP admission budgets are shared. It reconstructs a persisted
project on cache miss or server restart. The local operator should restart
to pick up any changes made directly to an active project's files.

The React picker creates/opens a project (also `/?project=slug`) and saves
current map view, styles, visibility, opacity and layer order within the existing hierarchy. The layer arrows reorder among siblings only: a layer cannot silently cross its parent group boundary. A neighboring subtree moves as a whole; empty groups retain their position in paint-order edits. Use the structure editor’s explicit ↑/↓ controls to move any group or layer among its siblings, including empty groups, and the separate parent selector to reparent intentionally. Hidden layers and all inherited filters are preserved. The visible tree and paint stack use the same order before saving.
The native structure modal can add operator-configured aliases, catalog tables or reusable local GeoJSON/GeoTIFF assets including a selected GeoPackage vector normalized into GeoJSON, create groups/layers, move nodes without cycles and edit nested typed AND/OR groups using actual table metadata. The visual editor restores the existing tree, preserves inherited conditions, and supports adding/removing/reordering conditions. Unknown saved structures are not silently replaced. See [visual query builder](VISUAL_QUERY.md). Group filters require one compatible catalog table in all children; local file filters remain unsupported. The upload library supports the bounded formats described in [dataset library](PROJECT_DATASETS.md).

`GET /api/projects/{slug}/available-sources` lists operator-approved aliases and catalog tables for the picker; `GET /api/projects/{slug}/catalog/{source}/{table}` reuses bounded, read-only table metadata with no actual row values.

For a selected active PostGIS leaf, `POST /api/projects/{slug}/layers/{layer_id}/query-preview` builds an SQL template from the server-resolved binding. The persisted source's own filters, inherited group filters and leaf filter are retained; an optional typed condition tree is added with AND for the template only. An optional `columns` array selects 1–32 distinct discovered scalar fields; by default the legacy SELECT t.* template remains unchanged. Request examples:

```json
{"limit":100}
```

```json
{"limit":100,"filter":{"op":"gte","column":"priority","value":2}}
```

The generated SELECT is not executed and no project settings are changed. Only existing bounded read-only table metadata is queried. Values are not echoed, SQL is parameterized, the response has `executed:false` and parameter types, and successful responses use `Cache-Control: no-store`. Limit 1–1000; 32 KiB request body; existing filter depth/node/value bounds apply to the combined filter. The request cannot choose a different source/table/connection; unknown project/leaf is rejected, and non-catalog layers do not support this preview. In Studio open **Data and filters** of a selected leaf, then form SQL; optionally add a typed condition without changing the map.
Project namespaces are not authentication or database tenant boundaries.

## Future AI chat-to-layer proposal

A chat provider should receive only user-selected descriptions, public source
alias + table metadata, sanitized field names/types and the current style
schema. Never send DSNs, environment names/values, actual private record values,
arbitrary files or whole project directories. Define a typed *proposal* with
`project_id`, current revision, human description and candidate
`ProjectDraft` (or an allowlisted list of add-group, add-layer, update-style
operations that compiles into this draft). Require the same server-side
validation as manual draft save, reject invented source IDs, review a
human-readable diff before persistence, and do not give the model any
filesystem or execution authority. AI style and chat proposals remain preview-only; they cannot change the active
project without an explicit user review and project activation.

### Project-local image symbols and AI
Each active project uses an independent `.patterns` directory below its
validated slug directory. Upload through `POST /api/projects/{slug}/patterns`
and preview through `GET /api/projects/{slug}/patterns/{asset_id}`. Storing
the same SHA identifier in two projects requires importing the bytes in each;
unknown image patterns or point-image IDs cause activation to reject the
configuration. A configured-source clone copies primitive defaults, not
image assets from the legacy demo. Use the project's own import or a
server-owned approved built-in preset. Symbol URLs never resolve arbitrary files.
The optional server AI provider's configuration is global and write-only,
while `/api/projects/{slug}/ai/chat` and `/ai/style/generate` validate exactly
the selected project's active layer aliases. No geodata or credentials are
passed to the provider. Terrain derivation uses the operator's registered DEMs
and produces a download (does not automatically modify a project).

### Project smoke checks

`cargo test live_projects::tests` covers the scoped Axum router and actual PNG/WMS/ZIP render bytes.
`python3 tests/project_scope_http_smoke.py target/debug/map-tile-render-gpu` verifies an actual standalone HTTP process restart (requires Pillow).
Optional native UI fixture: install Playwright + Pillow, build the React app, then
`python3 tests/project_editor_browser_smoke.py web/dist`. This checks source/group
selection, typed filters and explicit activation over deterministic **mock APIs**;
it does not claim a live PostGIS connection. It supports `MAP_BROWSER_EXECUTABLE`
and `MAP_BROWSER_SHOTS` overrides.
