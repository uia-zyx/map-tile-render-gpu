# Persistent projects and style library

Project storage is opt-in. Set `MAP_PROJECTS_DIR` to an absolute, private,
server-owned writable directory (in Compose, mount a persistent volume at
`/app/projects`). Disabled storage appears honestly in the status route.
The server stores named style JSON and an editable project draft; neither
operation changes active render configuration. The directory is **not** a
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
    draft.json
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
placed in the project's assets directory by an operator.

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
64 sources, 128 layer/group nodes up to eight levels, 512 listed assets and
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

Catalog aliases and filter identifiers are syntactically validated; they are
not resolved against a live database at draft-save time. Before applying to
live configuration, an implementation must resolve catalog ID/table aliases
against existing configured sources, validate columns/types and parameterize
filters, validate supported asset format/CRS and size, check duplicate IDs,
convert draft model into the actual server config and test rendering, then
explicitly approve an atomic config swap and restart. This release intentionally
does not offer an apply endpoint or silently generate executable configuration.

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
filesystem or execution authority. No provider/chat-to-layer endpoint is
implemented here; existing opt-in style proposals remain unchanged.
