# Experimental PBR materials V12
Five compact 256px complete CC0 photoscanned profiles: grass, earth,
roof tiles, aerial asphalt and concrete facade. Diffuse, OpenGL normal,
roughness, ambient-occlusion and height source maps are verified against
published source size/MD5 and independently SHA-256 hashed in
[src/engine/material_assets/manifest.json](../src/engine/material_assets/manifest.json).
The packed height/AO texture stores original displacement-derived height
in R and AO in G. The assets are from [Poly Haven](https://polyhaven.com/license),
with exact source pages/URLs and derivative hashes in the manifest.

The GPU uses real derivative-based trilinear/anisotropic filtering, linear
diffuse mipmaps, renormalized normal mipmaps and variance-increased
roughness to suppress distant specular sparkle. The new albedo, sampled
normal, roughness and micro-AO affect actual PBR lighting. Source height
provides a one-step bounded UV parallax offset only at close resolution,
faded at grazing angles and with imagery overlay; this does not change
building geometry, occlusion silhouettes, terrain elevation or shadow
caster positions. The preexisting explicit native ground mesh displacement
remains limited to compatible tessellated surfaces.

Explicit building surface UVs come from the physical feature chart. Roof
tiles, bitumen and vegetation select suitable photoscans, while concrete
facade relief is an illustrative proxy for stucco, stone and brick; it is
not an observed material measurement. Metal/copper/opaque glazing/wood use
analytic material lobes and existing color profiles, not fake measured
textures. Water uses analytic filtered normal variation and dielectric
Fresnel, not a photograph of water. The source orthophoto albedo overrides
synthetic diffuse where valid, with synthetic detail reduced to avoid
inventing measured roof texture. Actual facades and materials depend on
available tags/overrides and remain illustrative.

CPU reference retains the independently implemented lightweight bandlimited
semantic tint/texture behavior, not these GPU photo/PBR maps. Live GLB exports a bounded standard glTF material subset: the actual source-backed diffuse, normal and packed occlusion/roughness maps for supported building profiles, shared by material family. Imagery has priority on covered roofs, and analytic shader lobes/height parallax are not reproduced. Alpha-tested foliage is exported with a shared RGBA atlas and standard MASK mode, retaining solid polygon volume and distant LOD. It does not execute the server GPU shader. Native proof:
```
cargo run --example oblique_material_v12_demo -- proof
```
Actual SwiftShader Vulkan four-sample texture on/off renders changed
234,876 / 253,593 / 232,313 pixels in city, close and night 512² examples.
This is GPU execution proof, not a physical GPU throughput benchmark.
Revalidate server cache lineage, source imagery behavior and quality mode
after integration. Requires the independent building material sidecar
(`Mesh::material_surface(index)`) to use semantic charts.
