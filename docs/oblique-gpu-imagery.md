# Experimental georeferenced GPU raster albedo
The optional bounded ImageryGrid from the source raster registry is uploaded
to the existing 3D GPU device. A dedicated texture/sampler uses original
projected world XY and applies only on the explicit `Mesh::uses_imagery`
surface eligibility (DEM base and draped layers), never on extruded
buildings/placed models. The source is not composited over the rendered screen.
Normal/multiply and opacity are applied to material albedo before lighting.

Source RGB is decoded and premultiplied in linear light; GPU texture format
is sRGB encoding of the premultiplied channels with source alpha. Exact
area-filtered mipmaps include non-power-of-two source dimensions. Texture
sampling uses projected surface derivatives and adapter-supported anisotropy,
clamps at the raster edge, and explicitly bypasses outside-bounds/no-data.
Unpremultiplication after sampling prevents transparent-cell black halos.
The texture is reused for identical source contents; bounds and blend remain
per-render uniforms. With imagery removed, a transparent texture is bound.
PBR linear-light blend need not exactly match the CPU cartographic encoded
color blend; PBR lighting also deliberately affects the resulting albedo.

Native comparison: `cargo run --example oblique_gpu_imagery_demo -- proof`.
Actual SwiftShader Vulkan four-sample proof confirmed exact georeferenced
red/green/blue quadrants in unlit mode, preserved masked and outside-bounds
ground, unaffected raised roof, actual multiply/opacity and byte-identical
no-imagery output after removing imagery. A real satellite/orthophoto source
remains source data; any simulated 3D lighting/geometry is derived from it.
No claim of physical GPU performance.
Requires the independent ImageryGrid/mesh sidecar implementation; do not
integrate without it. Include source revision, blend/opacity, geometry and
quality in derived cache identity. Remove the earlier GPU imagery guard
only after the route uses this actual texture-capable native renderer.
