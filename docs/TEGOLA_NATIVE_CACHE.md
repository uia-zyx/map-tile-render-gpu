# Native Tegola cache ingestion (initial encoded-MVT profile)

RustMap can consume a standard local Tegola aggregate file-cache key
(`basepath/map/z/x/y`, no extension) without starting a Tegola HTTP server,
a child process, or a database connection. The producer owns atomic publication
and same-key writer coalescing; this reader does not regenerate a missing key.
Use a project/revision-specific immutable map name.

```rust
use map_tile_render_gpu::sdk::{Backend,MvtLayerSpec,MvtVectorScene,TegolaCacheTile,Style,Tile};
use std::collections::BTreeMap;
# fn main() -> anyhow::Result<()> {
let child=Tile::new(22,1280130,1280130)?;
let cached=TegolaCacheTile::read(std::path::Path::new("/local/cache"),"rms_project_revision",child,14)?
    .ok_or_else(||anyhow::anyhow!("source cache miss"))?;
let source=cached.decode()?;
let scene=MvtVectorScene::from_tile(&source,&MvtLayerSpec{
    name:"l_7061726b".into(),
    fields:BTreeMap::from([("kind".into(),"String".into())]),
    filter:None,
})?;
let png=scene.render_png(child,&Style::default(),Backend::Cpu)?;
# Ok(())
# }
```

The same `cached.bytes` are the original gzip/raw MVT payload for the actual
`cached.anchor` XYZ. In MapLibre, set the vector source maxzoom to the anchor
level: the client requests that real tile and overzooms it. Do not serve raw
parent bytes under a higher XYZ coordinate, as that moves the geometry.

- The decoder is shared with native legacy MBTiles, not a second protobuf implementation.
- Parse once per cache tile and reuse selected native scenes. Each layer has an explicit
  scalar field contract (String, Number, Boolean); SQL/catalog predicates must be frozen
  by the producer. Only compatible display styles may reference selected attributes.
- Missing cache key differs from a valid encoded empty tile. The reader fences path,
  size, file replacement, ancestor coordinates, malformed protobuf and gzip.
- The initial native SDK profile supports basic paint, typed selected predicates,
  direct field labels, symbol-pass conditions and selected feature-zoom/fill/declutter
  fields. Advanced implicit road/civil/building styles and expressions fail closed;
  project masks/assets are not resolved by the local SDK.
- This is **encoded MVT geometry**, not full original EWKB. Buffer clipping,
  quantization, source simplification and missing original line continuations may change
  labels, dash phase, polygon centers and sub-pixel geometry across anchor boundaries.
  At extent 4096, z14→z22 samples represent approximately 16 screen pixels
  per source-grid step. MapLibre and native raster use the same source bytes but do not
  promise pixel-identical rendering or lossless original SQL equivalence.
- Current wire/legacy SDK caps: 2 MiB compressed/raw input, 8 MiB expanded
  representation, 8 MiB decoded layer estimate, 20,000 MVT features, 250,000
  vertices per layer. Managed project generations have a separate admission
  contract below. Dense source tiles may still reject;
  these limits remain enforced for the single generated vector cache; unsupported requests fail closed, not through an alternative parent cache.
- The direct Rust API supports CPU and existing explicit Vulkan/CUDA SDK backends.
  Server selection and persistent producer IPC use the same validated cache; no GPU or complete world validation is implied by a CPU fixture.

Tegola file adapter contract: official v0.21.2
[`cache.Key.String`](https://github.com/go-spatial/tegola/blob/v0.21.2/cache/cache.go),
[`file.Cache.Get/Set`](https://github.com/go-spatial/tegola/blob/v0.21.2/cache/file/file.go),
[`atlas.Map.Encode`](https://github.com/go-spatial/tegola/blob/v0.21.2/atlas/map.go).


## Validated project publication profile (v2)

The local compiler manifest `rms-tegola-cache-v2` names a private immutable
map and exact scalar field/geometry contracts. `TegolaProjectCache::open`
validates the manifest and common native/producer limits. Its native
`read_ready(target)` works without any service: it verifies both the exact
official cache file and the generation-private publication proof (SHA-256,
key, anchor and profile), including a second proof read. Missing proof is
not a published tile; mismatching proof fails closed.

On Unix, asynchronous `acquire(target)` first tries that direct read. Only
a miss connects to the configured persistent local Go worker via a bounded
Unix socket request. A pending token identifies a private staged gzip file.
Rust verifies its exact size/digest, validates all MVT layers/fields/geometry
kinds and selected predicates, and only then authorizes commit. Unexpected
layers, fields, feature IDs, unknown protobuf fields and unused dictionary
values are rejected before publication. Authorized nullable columns may leave
unused key names. Parallel PostGIS may repeat the same authorized dictionary
key string at different indices; every feature must still contain each
logical property at most once (including aliases), with the declared scalar
type and membership. Unknown/conflicting fields remain rejected, and original
PBF bytes and feature order are retained. Cold PNG callers reuse the decoded
validated layers; warm MapLibre callers may use original verified bytes
without decoding. The trusted private cache is not a cryptographic signature
against a privileged operator who can alter both file and proof.

`sdk::mvt_required_fields(style)` is the same pure explicit dependency
collector used by native MVT paint validation; project compilation must check
source schema and explicit field authorization separately. Hidden SQL
predicate-only fields remain hidden. Only predicates whose fields are
explicitly projected can be independently rechecked in encoded MVT. The
project profile caps the total decoded estimate at 32 MiB. Newly compiled
attested managed sources can allocate that existing aggregate allowance to a
single dense layer, instead of an artificial 8 MiB per-layer limit. The
immutable manifest hashes the exact allowance: existing 8 MiB generations
and newly compiled external sources keep their original default contract.
There is no environment switch or increase to wire, feature, vertex, command
or aggregate limits. Geometry and property charges are checked during native
allocation. At most four admitted dense decodes hold full estimated 32 MiB
slots through request-local native rendering; excess concurrency reports a
retryable busy condition. This is a conservative budget estimate, not a
measurement of process RSS. Ordinary small decodes do not consume those
extra admission slots.

This is an isolated native API; wiring it into Studio's live project renderer
and MapLibre route is separate work. The native producer is a persistent Go
worker on Unix, not a Tegola HTTP service. Direct warm file/SDK rendering is
platform-neutral subject to local filesystem support.

### Existing saved projects and PostgreSQL geometry

The saved project schema, IDs, filters, paint, history, imported PBF and database are not rewritten to adopt Tegola. An operator can plan and activate a compatible saved revision against the existing attested database, without another OSM import. Re-prepare/activate an existing managed project to adopt the new bounded
admission manifest; old files/proofs are not changed and another OSM import
is unnecessary. A new source/filter revision requires an explicit new cache generation; unsupported geometry or style receives a diagnostic reason. Old generated vector-cache preferences/files are ignored and never cleaned automatically. A historical reserved `regional` source in plain `map_region` is still managed but cannot be verified as an immutable generation; activation requires explicit validated data revision, never a hidden direct query. A separately authorized external catalog alias is unaffected. Final PNG, raster caches and generic MBTiles/archive input support remain separate.

For cold PostgreSQL tiles, spatial predicates, transformation, source-side simplification, membership, clipping and MVT quantization run through native PostGIS SQL under the compiled source contract. Rust validates and decodes the same persisted PBF, then prepares visual paint/labels and rasterizes on the selected renderer; these visual operations are not a second database geometry cache. A verified warm tile reads from the Tegola file cache, without SQL. Limits and quantization remain explicit; not every original native geometry operation can be reconstructed from clipped MVT.
