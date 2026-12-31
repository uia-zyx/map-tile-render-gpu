# GPU cutout foliage and true directional-depth alpha
The actual embedded CC0 leaf atlas and CPU's shared, coverage-preserving
mip chain are uploaded once to the GPU. The upload uses sRGB-encoded linear
premultiplied color, preventing transparent edge color bleed. Only mesh
triangles with explicit foliage UVs sample this texture; ordinary geometry
is untouched. Source alpha cutoff 0.45 is applied before any visible color
or depth write, even in texture-disabled comparison mode. Source leaf RGB
multiplies the per-instance tint in linear light.

The native directional shadow pass separates ordinary opaque depth-only
geometry from foliage casters, using the same actual source alpha mask and
texture gradients for cutout shadow depth. This avoids opaque rectangle
shadows or expensive texture processing on all terrain/building casters.
The CPU geometry lighting implementation independently uses the same
source UV masks. The asset is not an observed individual tree species or
actual tree placement; pine and other non-card assets retain separate
existing geometry behavior.

Native actual comparison:
```
cargo run --example oblique_gpu_foliage_demo -- proof
```
A transparent card must render identically to missing geometry with and
without shadows; actual leaf silhouettes and perforated shadows occupy
fewer pixels than the same solid card. Software Vulkan native proof:
0 transparent pixels, 4,627 leaf vs 21,581 solid-card visible pixels,
4,043 vs 8,655 shadow pixels. Texture-disabled mode preserves the opacity
mask. No physical GPU throughput claim. Requires the independent foliage
mesh sidecar and verified embedded leaf texture/mip source module.
