# RustMap Studio v0.2.0

A new minor application/SDK version, with the C ABI remaining **v1**. The
experimental 3D renderer now includes physical measured DEM grounding, local
georeferenced imagery, bounded WGPU PBR/CPU raster and CPU BVH ray tracing,
CC0 material and leaf-cutout assets, optional supplied roof relief, synthetic
sensor effects, world-referenced solar presets and volumetric cloud profiles.
The existing 2D PNG/vector rendering interfaces remain distinct.

## Build and compatibility

- CPU-only: shared normal image with the CPU reference 3D backend explicitly
  selected by `renderer-cpu`.
- NVIDIA, DRM and WSLg: explicit hardware WGPU graphics backend for 3D; strict
  GPU selection is not allowed to silently fall back to CPU.
- CUDA image: CUDA 12.5.1 kernels are used by the existing **2D** compute
  rasterizer. 3D uses WGPU, not CUDA. CPU BVH ray tracing is available only
  outside strict hardware mode. Hosted CI validates software Vulkan and
  compiled/packaged CUDA kernels; this is not physical GPU benchmarking.
- Both image targets compile the same reviewed embedded material/foliage
  resources and carry manifests in `/usr/share/doc/rustmap-studio/`. Source data
  stays local/operator-selected; an example map configuration is not a
  downloaded real-world DEM or orthophoto.
- With BuildKit the Cargo dependency layer is separate from changing Rust
  code, the compiled target cache is locked, and UI-only changes reuse native
  layers. No tests were removed. The published versioned images are tested by
  digest before immutable tags are promoted.

Use the current repository's existing launcher or a named Compose service.
For a normal auto-detect deployment, retain the default renderer and
`MAP_OBLIQUE_BACKEND=auto`. The explicit profiles bind the backend rather than
accepting a conflicting host override.

```sh
docker compose build renderer
docker compose --profile cpu up -d renderer-cpu
# Stop the CPU profile before starting the matching hardware service.
docker compose --profile cpu stop renderer-cpu
docker compose --profile gpu-nvidia up -d renderer-nvidia
```

## SDK deliverables

The release builds the Python wheel and source distribution, Rust source
crate, optimized x64 Linux native library bundle and tested x64 Windows
portable native bundle with Rust/Python/Go/PHP consumers. The C ABI stays
v1; the package version is 0.2.0. Linux and Windows native artifacts must pass
the independent four-language local/offline pixel oracle before upload.
Release checksums and source commit accompany the assets. The release
workflow does not overwrite existing assets and does not attempt to publish
to PyPI or crates.io without their separately configured ownership and
credentials.

Generated environmental conditions are simulation profiles, not observed
weather or satellite photography. Real-source licensing and attribution
remain associated with each source.
