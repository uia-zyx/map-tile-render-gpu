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
- Current native security caps: 2 MiB compressed/raw input, 8 MiB expanded/decoded
  representation, 20,000 MVT features, 250,000 vertices. Dense source tiles may reject;
  this adapter does not replace the strict lossless parent cache automatically.
- The direct Rust API supports CPU and existing explicit Vulkan/CUDA SDK backends.
  Server project selection, persistent producer IPC, other language bindings and the
  project UI require separate integration; no GPU or complete world validation is
  implied by a CPU fixture.

Tegola file adapter contract: official v0.21.2
[`cache.Key.String`](https://github.com/go-spatial/tegola/blob/v0.21.2/cache/cache.go),
[`file.Cache.Get/Set`](https://github.com/go-spatial/tegola/blob/v0.21.2/cache/file/file.go),
[`atlas.Map.Encode`](https://github.com/go-spatial/tegola/blob/v0.21.2/atlas/map.go).
