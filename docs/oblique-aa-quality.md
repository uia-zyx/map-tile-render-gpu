# Experimental 3D antialias and texture quality
Native GPU supports a real four-sample MSAA color/depth-stencil render target
with hardware resolve, when the chosen adapter supports both. A single-sample
and a multisample pipeline set share one device, material textures and buffers.
The directional shadow depth remains single-sample. Sampling settings are
`0=auto`, `1=performance`, `4=high`; a complex tile or unsupported adapter
falls back to the single-sample path. The result reports the **actual**
`aa_samples`, and the adapter reports the maximum supported count.
Resolved transparent edges are converted back to straight alpha for PNG output,
avoiding dark fringes over no-data. The geometry is not changed.

The shader uses explicit world-space fragment derivatives for texture Grad
sampling, mip filtering and an anisotropic sampler (up to 8 if supported;
otherwise trilinear). The procedural material frequencies are attenuated by
actual projected surface footprint, including steeper than nadir terrain and
walls. Mipmaps retain linear-light diffuse and renormalized normals.

CPU 4-sample globally indexed subpixels resolve in linear light and straight
alpha. A conservative aggregate work estimate enforces the former CPU total
work cap; when exceeded, the renderer returns the 1-sample quality path.
Any sample-quality fallback must be reported honestly rather than presented
as high quality. Separate metatiles with different budgets may use different
AA modes, but crops of one metatile use the same rendered pixels; independent
CPU tiles with equal quality and source geometry have identical samples.

Native comparison: `cargo run --example oblique_aa_demo -- proof`.
Actual SwiftShader Vulkan reported 4 samples and anisotropy 8. White triangle
on transparent DEM had 0 partial coverage pixels without AA, 496 with GPU
MSAA, 444 with CPU four samples; partial RGB stayed white. The 512² city CPU
median was ~24.7ms single vs ~117ms four samples, software Vulkan ~1.20s
both modes on the test fixture (shared machine, not a physical GPU benchmark).
CPU child and parent metatile 4-sample outputs were byte-identical.
Bump the 3D derived cache lineage and include quality in cache identity when
integrating this setting in a server. Runtime request quality should be wired
to actual native APIs, not just a frontend label.
