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

> **Current v0.2.0 update:** the statements in the initial proof below describe the
> original prototype. The current native renderer has actual light-space shadows,
> shared photographed CC0 material maps, measured DEM grounding, local imagery
> drape, leaf cutouts, five solar modes and world-referenced volumetric clouds.
> See [v0.2.0 release notes](release-v0.2.0.md) for supported Docker profiles
> and release verification; physical GPU performance remains unmeasured.

## Initial shader and geometry parameters (historical proof)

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

## Server route and layer editor

Set `MAP_OBLIQUE_BACKEND=wgpu` on a server or in the root/example Compose
environment; restart the renderer. `cpu` retains the independent CPU reference. `auto` (default during the experiment) tries a physical graphics GPU,
then falls back to CPU reference if the global strict hardware policy is off,
or if the explicitly selected 2D renderer is CUDA. CUDA compute mode keeps
`MAP_REQUIRE_HARDWARE_GPU=1` for 2D; the CUDA image and Compose profile now default
the independent 3D engine to `auto`. An explicit `cpu` 3D selection also works
with strict CUDA 2D. No CPU fallback is allowed for other strict GPU renderers.
`NVIDIA_DRIVER_CAPABILITIES=compute,graphics,utility` requests graphics support
but cannot supply unavailable host Vulkan/OpenGL drivers. On Docker Desktop WSL2
a working CUDA kernel or nvidia-smi is not proof of graphics capability.
The renderer logs discovered adapter names/types/vendors and initialization errors.
Strict graphics initialization errors are cached until the renderer restarts
rather than retried for every tile. Inspect graphics with `--gpu-info`,
`--vulkan-info` or `--gl-info` and restart after correcting the driver exposure.
Explicit WGPU requests fail with 503 if no eligible adapter initializes;
there is no mislabeled CPU PNG. `/tiles3d/capabilities` reports the actual
backend, adapter, hardware flag and PBR support, and every tile returns
`X-Map-3D-Backend` and `X-Map-3D-Cache`. Per-layer `scene3d.material`
properties are editable in the 3D inspector and saved with the project.
The CPU reference ignores GPU material properties; the GPU applies them to
world-space meshes. Displacement is rejected in saved layers until a
tessellated DEM source is wired, but native mesh API supports it directly.
Final PNG cache identity includes backend adapter, renderer version and
serialized saved styles, in addition to camera, light, tile and source stamp.

## Verified software Vulkan sample

SwiftShader CPU device, Vulkan, synthetic 12,106-triangle 1024² scene.
Five render+readback samples each: day p50 3.12 s, night 3.79 s, overhead
2.80 s (software and concurrent build; not physical GPU throughput). Changing
only the water material altered 226,304 pixels. Independently rendered
256px children compared to a single 1024px metatile differed at 67 of
1,048,576 pixels (0.0064%, max single-channel delta 84; rasterization edge
differences remain). Same-metatile server crops share one render; adjacent
independently rendered metatiles are not guaranteed byte-identical.

The optimized shader skips subpixel procedural octaves and uses power-of-two
periodic lattice hashing. In the shared software Vulkan proof the same
synthetic scene measured p50 2.45/1.97/2.52 s (day/night/overhead), with
44 of 1,048,576 independently rendered pixels differing (maximum channel
delta 85). These are not controlled physical-GPU performance numbers.
