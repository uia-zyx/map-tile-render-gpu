# Project-scoped GIS agent tools

Select **Entire active project** (or individual layers) and approve the selected
structure, stored styles, typed query predicates and context for the configured
provider. The model chooses tools, not raw database operations. Source values
still require a separate per-request approval of administrator-allowlisted
columns. The provider destination is pinned for the request.

- `project_info`: ordered selected active layers and renderer capabilities;
  no other projects or unselected layer details.
- `inspect_style`: effective typed style and render options, including advanced
  style configuration, effective raster display settings, shared-query group
  presence (boolean only), and inherited typed catalog filter, including a
  normalized manual SQL-WHERE selection. Raw SQL text and internal query group
  identifiers are not transmitted. Mask layer references
  are translated to selected aliases (or marked unselected); the configuration
  object containing connection env names, credentials and filesystem paths is
  never provided.
- `sql_preview`: validates optional projection and typed filter; no execution.
- `query_check`: validates the typed query against the real selected catalog
  schema, retaining inherited predicates; optionally runs a bounded read-only
  query when projected columns and all model-supplied filter columns have been
  explicitly approved. Reports the **observed** number of rows up to limit 20,
  not a total count, and never forwards the rows via this tool. The separate
  `sample` tool can return consented scalar values.
- `propose_style`: validates a basic vector style (fill, stroke, point, width,
  radius, generalize) and/or visibility/opacity on a selected layer. No direct
  writes. On a completed response the browser shows a review card with
  **Apply to draft**; a changed layer invalidates the card. This reuses the
  existing draft and linked-style guard. Save remains a separate explicit
  project operation. Advanced rules, labels, patterns, masks and other
  non-basic properties are retained, and remain available for inspection;
  advanced-edit proposals and arbitrary SQL are not supported by this slice.

Provider errors, metadata failure, unsupported source types, context/step/time
limits and unapproved query execution are explicit. No network calls are made
by the tests except the loopback mock provider and local PostGIS fixture.
