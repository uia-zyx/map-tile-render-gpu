# GPU coincident DEM overlay depth ordering
Terrain drape clips road/polygon geometry to the exact same measured terrain
facets. The former very wide fixed camera depth range loses precision for
coplanar layers at oblique angles: lower layers may leak through the upper layer.

The GPU now fits camera depth to the actual DEM altitude range and the
projected screen rectangle. A private Mesh sidecar records only draped
primitives; each distinct draped layer has a bounded eight-depth-quantum
priority. A separate terrain fragment entry evaluates the actual projected
physical face depth at the exact pixel center, instead of interpolating
vertex depth through different fixed-point triangle edge setups. In particular
a tiny per-layer vertex depth bias alone was inadequate under software Vulkan.
Normal raised solid faces retain standard hardware depth rasterization. The shader receives exactly the same world-space vertex positions,
normals, materials and sun-shadow geometry. Raised building/model vertices
do not receive this bias. CPU raster semantics are untouched. The bounded depth-priority method resolves most coincident depth failures,
without a physical elevation offset. Independent triangulated polygon edge
coverage can still leave isolated pixels. The software-Vulkan native regression
on 512×512 images at 0/30/45/60° reduced lower-layer leak pixels by over 99.85%,
to 22/15/11/12 respectively; raised building masks and RGB were byte-identical.
This does not demonstrate physical GPU throughput.

The sidecar is available as `Mesh::is_draped(index)` for live scene export.
It remains aligned through adds, truncation and rigid tail operations.
Native reproducer:
```
cargo run --example oblique_drape_depth_demo -- proof
```
It compares layered, differently triangulated coincident terrain overlays
to a single-top-layer reference at 0/30/45/60° tilt with a raised building.
Bump the GPU PNG cache lineage after changing this behavior.
