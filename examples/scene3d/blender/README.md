# Experimental Blender renderer (offline only)

Blender is optional; the normal RustMap renderer and Docker Compose are unchanged. This experiment takes the **same self-contained GLB** (binary glTF) exported by RustMap Live 3D and renders it using Blender 4.3+. No extra data import, geometry invention, satellite imagery download, or external script execution on the web server.

## Run

With Blender installed and on `PATH`, start your normal RustMap server and save a GLB from an existing project and tile, using the same query parameters as Live 3D:

```sh
# Substitute an actual project slug and tile coordinate.
curl --fail --output model.glb 'http://127.0.0.1:8082/api/projects/scene-natural/scene3d/17/X/Y/model.glb'
python examples/scene3d/blender/render.py model.glb blender-comparison --size 512 --samples 32
```

The input must be a self-contained GLB (external resource URIs are rejected); only use trusted local models. The launcher writes to a new directory and will not overwrite existing output. It does not configure the server, accept remote jobs, or alter project/store data. For a single engine:

```sh
# CPU ray/path tracing; explicitly disable denoising only if unavailable in the build.
python examples/scene3d/blender/render.py model.glb cycles-cpu --engine cycles --no-denoise
# NVIDIA RTX: OptiX, with a matching driver and Blender compute device.
python examples/scene3d/blender/render.py model.glb cycles-rtx --engine cycles --cycles-device optix --size 1024 --samples 64
# EEVEE chooses its graphics backend; a working graphics driver/context is required.
python examples/scene3d/blender/render.py model.glb eevee --engine eevee --view oblique
```

Cycles device choices: CPU, CUDA, OptiX, HIP, oneAPI, Metal (only if supported by that Blender build, hardware and driver). An explicit GPU choice fails if no matching device exists, rather than silently switching to CPU. Cycles denoising is requested by default and failure is reported; `--no-denoise` explicitly selects raw sampling. Eevee does not use Cycles' denoiser. The number of samples in the two engines is not an equivalent quality or cost metric.

Both engines receive identical local geometry, materials, orthographic camera, sun, background and tone mapping. `--view nadir` looks straight down; `--view oblique` tilts the camera. The image is an illustrative render, **not an observed satellite image**. Camera fitting is to the exported geometry bounds, not yet georeferenced pixel-exact to RustMap PNG tile bounds. The input GLB's provenance and SHA-256, bounds, geometry counts, device selection, render elapsed time and camera are stored in `comparison.json`. Partial failures are recorded; a failed engine returns nonzero. Its companion PNG JSON records settings. Engine timing excludes Blender launch but includes writing the PNG; no physical GPU benchmark is implied.

## Instancing and eventual UI integration

The current RustMap GLB exporter emits one baked mesh with material groups; this deliberately preserves geometry but does **not** make new instances out of that mesh. Blender's glTF importer supports `EXT_mesh_gpu_instancing` as shared mesh data. A next step is to extend the native exporter to emit stable reusable asset meshes and instance transforms for repeated tree, shrub and vehicle geometry (keep individually shaped buildings/roads/relief untouched). Record source attribution and synthetic-object flags; verify counts and silhouette equivalence before replacing the baked path. This avoids trying to infer object identity from triangulated output. The current comparison reports source faces, object count and unique meshes rather than claiming memory savings.

Do not add an online toggle until a worker contract is established: fixed local scene manifest, controlled Blender subprocess (no arbitrary script/file paths), private job directories, bounded scheduling by free system/device memory without silent content omission, cancellation/timeouts, GPU discovery and independent cache identity including engine/version/device/camera/samples/denoiser. Compare same exact world bounds and scene revision; preserve existing RustMap renderer as default. The current Live3D endpoint only supports zoom 11–22, so this experiment does not override zoom acceptance or resolve detail missing from upstream geometry.

## Official references

- [Blender GPU rendering devices](https://docs.blender.org/manual/en/4.2/render/cycles/gpu_rendering.html)
- [Blender glTF import/export and instancing](https://docs.blender.org/manual/en/4.2/addons/import_export/scene_gltf2.html)
