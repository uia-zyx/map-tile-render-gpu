# Experimental independent GPU 3D tile renderer

This is a native offscreen WGPU backend for the experimental north-up,
ground-registered 3D mesh rasterizer. It consumes actual world-space
triangles, not 2D imagery. Projected depth is camera-relative; a depth/stencil
target resolves foreground geometry and masks overlapping flat-ground shadows.
The output is RGBA suitable for independent PNG encoding.

`GpuPbrRenderer::new(require_hardware)` follows the existing `MAP_GPU_BACKEND`
(`vulkan`, `gl`, `auto`) and `MAP_GPU_VENDOR` selection, including strict
`MAP_REQUIRE_HARDWARE_GPU`. The real adapter metadata is exposed. SwiftShader
and llvmpipe are software, not physical GPUs. WGPU selects actual available
graphics APIs; CUDA is a compute API, not an implemented graphics rasterizer.
A future CUDA path may accelerate terrain/mesh preparation or texture
generation on NVIDIA without duplicating this graphics pipeline.

`GpuPbrRenderer::render(mesh, rect, camera, background, lighting, palette)` 
uses reusable GPU buffers and color/depth textures (256/512/1024 px).
The caller may choose the existing independent CPU reference when the
accelerated renderer is unavailable. GPU and CPU results intentionally differ
and must not share PNG cache identity.

## Real implemented shader and geometry parameters

- Per-layer material palette keyed by existing triangle layer order:
  neutral, water, grass, ground, masonry, asphalt, and unlit.
- GGX metallic/roughness BRDF; directional light, ambient hemisphere, Fresnel
  reflection, occlusion factor and emissive RGB, distinct day/night lighting.
- Analytic periodic surface noise and analytic bump derivatives (water waves,
  grass, ground, masonry, asphalt). Pattern coordinates remain common across
  neighboring tiles; high-frequency detail is attenuated according to zoom.
- Bounded true vertex displacement on explicitly selected tessellated ground.
  Displacement is converted from physical metres into Mercator elevation;
  coarse untessellated surface polygons cannot gain detailed terrain from it.
- Ground-plane shadows only; no full 3D light-space shadow map or scene-wide
  ambient-occlusion bake yet. No reflection raytracing or animated PNG.
- No arbitrary external texture loading yet. Normal/bump maps in this
  experiment are procedural shader maps, not imported normal-map images.
  GLTF/PBR texture file import and automatic DEM/source coupling remain
  separate features.

## Reproducible local synthetic proof

```bash
MAP_GPU_BACKEND=vulkan cargo run --release --example oblique_pbr_demo -- /tmp/pbr-proof
```

The example renders a synthetic city with explicit geometry, building windows,
park, lake, and tessellated ground. It is not surveyed or OSM geography. It
writes day/night/overhead PNGs, reports real adapter metadata, render-only
timings (GPU render and readback, not PNG encoding, geometry acquisition or SQL),
checks the actual shader affects selected water pixels, and reports
independently rendered child-vs-metatile pixel differences. This is an
experimental visual backend, not a performance claim for untested physical GPUs.
