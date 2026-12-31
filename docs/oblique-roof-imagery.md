# Optional roof imagery in hybrid 3D
`imagery_roofs=true` optionally extends a selected georeferenced raster to
explicit building roof triangles. The default remains the existing
ground-only imagery, and synthetic 3D without imagery stays separate.
Only actual building generators mark roof facets; vertical facade triangles,
generic prisms (including tree trunks), model assets, and synthetic rooftop
equipment are never tagged. Tags survive DEM grounding and shadow removal.
The physical world-space geometry, roof height, normals and shadow geometry
are unchanged. CPU PNG and GPU PNG use the existing world-XY source sampling,
source NoData handling, opacity and blend; GPU imagery remains material albedo
before PBR lighting. The derived cache receives a distinct stamp only when
roof imagery is requested, leaving existing ground-only tiles unaffected.

Live glTF uses standard baked source-color textures. For covered normal/opaque
roofs an integral alpha mask permits a shared source texture with conservative
filter halo. Partial/masked/multiply imagery retains per-paint baked textures;
when existing ground plus roof materials exhaust the 24-texture budget, roof
facets retain original paint and the GLB extras `roofImagery` report requested,
textured and budget-omitted **source triangles**. Raised geometry stays exact.

Orthorectified imagery may be older than OSM geometry, and building lean or
DSM parallax may shift observed roof pixels. This is projection of source
appearance, not photogrammetric reconstruction or measured facade texture.
Actual source dates, licensing and mask restrictions still apply.

Native proof: `cargo run --example oblique_roof_imagery_demo -- proof`.
Compare normal roof, masked roof, generic prism and gabled building with the
option disabled/enabled in CPU/GPU PNG and GLB; verify no geometry mutation.
