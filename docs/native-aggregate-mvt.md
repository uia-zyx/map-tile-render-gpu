# Native aggregate MVT 2.1 preview

Opt in with the existing `MAP_MVT_ENABLE=1`. The capability
`style_features.aggregate_vector_mvt` additionally requires system GEOS
3.11–3.15 (fixed native library, existing GDAL deployment dependency) and
valid optional operator field configuration. The existing per-layer geometry-only
MVT endpoint and PNG composite remain separate and unchanged.

GET `/mvt-composite/{z}/{x}/{y}.pbf?layers=id1,id2` or the project-scoped
`/api/projects/{slug}/mvt-composite/...` returns one uncompressed MVT 2.1
message with up to 16 selected saved layers, in requested order. Each
source-layer name is `l_` plus the lowercase hexadecimal UTF-8 bytes of its
exact layer ID. Extent 4096; 1024-unit buffer (64 renderer pixels).
Inactive saved zoom/scale layers are named empty layers. Unknown, duplicate,
hidden, unsupported selected layers fail explicitly. The existing native
geometry-only style profile remains strict: no raster/hillshade, masks,
external symbols, labels/dashes/advanced styles, non-normal blending, hybrid
drawings or configured MBTiles; use PNG for unsupported styles. Paint padding
must fit the 64px buffer. Saved source/catalog filters, feature filter and
feature zoom are evaluated by the same native renderer scene.

The client uses the named layers and the saved paint metadata to create
MapLibre style JSON. The encoder reads the existing source/cache path and
deduplicates exact same source/filter/simplification/feature-zoom within the
request. Native GEOS clips to a bounded rectangle, coordinates quantize to
integer tile units, rings have standard winding and quantized topology is
validated. The ready geozero 0.15.1 MvtWriter/prost serializer produces MVT;
no manually assembled protobuf, external process, temporary dataset or
GDAL CLI on this aggregate request path. It rejects uncertain/collapsed
geometry or aggregate feature/coordinate/output budgets rather than
silently reducing selected data. Quantized vector preview cannot promise
byte/pixel identity for every complex style or clipping boundary.
The historical per-layer endpoint retains its existing GDAL route.

Default is geometry-only: no properties and no source feature IDs are
exposed. An operator can explicitly allow scalar attributes per exact scope and resolved layer ID with
`MAP_MVT_AGGREGATE_FIELDS_JSON={"global/roads":["class","rank"],"project/my-project/roads":["class"]}`.
A field permission in one project never authorizes a same-named layer in another.
Public viewer remains geometry-only. The request itself cannot authorize
fields, and absent/null attributes are omitted; non-scalar, overlarge or
unsafe numeric values in an allowlisted field are refused. Credentials,
unselected properties and raw SQL are never in the tile. The same source
can back several named output layers with different authorized field lists.

Aggregate admission: at most 16 layers, 20,000 parts, 250,000 input and
250,000 output vertices, 2 MiB attribute contract, 8 MiB final PBF,
12-second cooperative encode deadline, existing render permits and source
query limits. No blanket latency guarantee. This is a conservative native
preview first slice; standard MVT export, broader style support, legacy
MBTiles decode optimization and the separate full-feature offline archive
are independent.

Dependency: geozero 0.15.1 MIT/Apache-2.0, Rust MSRV 1.85 according to
its checked-in manifest, validated against the repository's Rust 1.89 in
the hosted diagnostic before any lockfile integration. GEOS is the existing
system library (dynamic). No dependency or public registry publication claim
until the exact resolved lock and runtime tests pass.
