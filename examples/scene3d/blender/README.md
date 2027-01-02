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

## Local job with cache and provenance

If RustMap is running on the same computer, you can skip exporting the GLB by hand. This experimental **local CLI**, not a public HTTP worker, accepts XYZ tile coordinates, an optional project slug, selected layer IDs, and a DEM selector. It only connects to `127.0.0.1` and builds the exact Live3D endpoint internally. No arbitrary URL, remote file path, proxy or redirect is accepted; the server must return a self-contained RustMap GLB. Use a private job directory you control.

```sh
python examples/scene3d/blender/local_job.py 16 34119 23896 --port 8082 \
  --project scene-natural --job-root ./blender-jobs --engine cycles \
  --cycles-device cpu --size 512 --samples 16 --view oblique --no-denoise
```

Substitute actual project/XYZ values; omit `--project` for the default unscoped server. Use `--layer forest --layer buildings` to select named layers, and `--dem off`, `--dem auto` (default project choice), or `--dem registry:regional-dem`. Select the existing scene project for style; the current GLB exporter does not export the PNG-only weather/sensor effects. `--engine both` compares Cycles and EEVEE; `--cycles-device optix` is explicit GPU selection and will fail, not silently use the CPU, if unavailable.

A successful job publishes its directory atomically only after the requested engine(s) finish: `scene.glb`, `manifest.json`, `render.log`, and `result/{cycles,eevee}.png` with per-render JSON. The manifest contains the source tile request, exact GLB SHA-256, server terrain headers, source provenance, Blender/version/binary and script hashes, render settings, and output checksums. The CLI reports `rendered` or `cache-hit` with the directory. It always fetches the source again to detect changes; CPU Cycles may reuse a complete checksum-verified local render of the same identity. Changing a render setting or source bytes creates a different identity. Use `--fresh` to force a new job after changes to local system libraries/hardware. EEVEE and explicit GPU jobs retain identities but are not reused until graphics adapter/driver identity can be attested. Never share this job directory with an untrusted process.

`--max-glb-mib` controls transfer capacity (default 512 MiB), `--fetch-timeout` controls GLB transfer, and `--render-timeout` controls each engine subprocess (default 3600 seconds). Exceeding capacity or timing out fails the job without publishing a successful cache entry; geometry is never silently trimmed. Disk and memory usage still depend on the scene. The job runner deliberately does not implement a public endpoint, permission delegation, GPU job queue, or automatic eviction. Existing offline `render.py` remains available for a specific local GLB.

## Blender inside RustMap Studio (regional example default)

The existing **3D Tiles → camera/render editor → Blender** section provides a single-centre-tile Blender preview in the existing map pane, without opening another page. It uses the saved project's native Live3D geometry (selected visible layer IDs, automatic saved/registered DEM and fallback height). Cycles is the initial engine; Eevee is selectable. Normal 3D PNG and Live 3D remain available. The preview camera is an illustrative orthographic Blender camera; it is not a georeferenced XYZ PNG layer and does not apply the current PNG imagery/weather/sensor effects. Missing geometry is not reconstructed by Blender.

The regional example's existing Docker Compose installs pinned Blender 4.3.2 Linux amd64 inside the renderer container and enables its local operator UI by default. From a checked-out repository:

```sh
cd examples
docker compose up -d --build
```

If the region is already imported, rebuild only your existing renderer service: `docker compose up -d --build --no-deps renderer` (or your selected CPU/GPU renderer service). No new Compose, service, host installation, access token or reimport is needed. The official archive (~369 MB) is checked against SHA-256, with a cached Docker layer. To use the smaller native-only image, set both `MAP_BLENDER_SUPPORT=0` and `MAP_BLENDER_ENABLE=0` in the same example .env. The standalone root Compose stays opt-in; a native local operator can install Blender 4.3+ and set MAP_BLENDER_ENABLE=1 and MAP_BLENDER_EXECUTABLE to its absolute path.

Open a saved project at z11–22 and choose Blender in the current camera/render editor. Select Cycles/Eevee and requested device, denoising, image size, samples and Blender camera; press **Render map centre**. Result preview and download appear over the current map. Native GLB preparation uses RustMap bulk render admission; external Blender uses a separate single-job slot, not the Rust render permit. Cancellation during preparation waits for native work to finish safely, then does not launch Blender; during rendering it terminates the direct Blender child. Native geometry/transfer/PNG capacities remain explicit failures, not silent geometry trimming. Job timeout and max image size are operator-set. Only the latest job is kept in private temporary storage; a new job replaces a finished preview. The source SHA-256, native DEM surface/grounding and actual Blender diagnostics accompany the result.

The no-token mode is strictly a **trusted local operator perimeter, not public authentication**. The example maps the renderer port to 127.0.0.1 only; local native requests require a loopback socket peer, and Docker resolves its exact private default gateway peer in the entrypoint. Exact loopback Host, same-origin mutations, project-scoped job IDs and public viewer disablement remain mandatory. Forwarding/proxy headers are rejected. Do not expose this port, disable the loopback binding, or route it through a public proxy; on a trusted nonstandard local Docker bridge use MAP_BLENDER_TRUSTED_PEER only for the exact actual private peer. Blender gets a sanitized environment without server credentials. GPU access depends on the container runtime/device drivers, and selecting CUDA/OptiX does not guarantee hardware support.

## Exact shared meshes (offline experiment)

Blender can render many explicit objects from a single shared mesh datablock. The standard glTF representation is multiple nodes referring to the same `mesh` index; each node retains its own transformation. This is actual mesh sharing, not a reduction of the number of visible objects or a lower-detail proxy.

`share_meshes.py` is an explicit, offline transformation for static self-contained GLBs which already have separate mesh definitions and node placements. It merges **only** complete identical mesh definitions: matching primitive order, material index, metadata, accessors and exact bytes of all positions, normals, vertex colors, UVs and indices. Node transforms, hierarchy, names and extras remain unchanged, and embedded texture bytes are checked after buffer compaction. It does not infer a template by proximity, similarity, color or a tolerance; no geometry is simplified. `EXT_mesh_gpu_instancing`, animations, skinning, morph targets, sparse/interleaved accessors, unknown extensions, and numeric custom extras (which might contain private index references) are deliberately not rewritten. Unsupported multi-mesh input fails explicitly instead of approximating; a single mesh or a valid scene without exact duplicates is returned byte-for-byte unchanged. Never use the tool to claim that all trees in an arbitrary scene share geometry.

```sh
python examples/scene3d/blender/share_meshes.py model.glb shared.glb
python examples/scene3d/blender/render.py shared.glb shared-render --engine cycles --size 512 --samples 8 --view oblique
```

The report `shared.glb.json` lists input/output SHA-256, bytes, nodes, triangle instances, unique mesh definitions and exact node-geometry verification. Standard Blender importing of a shared GLB preserves mesh datablock sharing. Render metadata additionally records `unique_mesh_faces` and `unique_mesh_vertices`; the number of rendered source faces is unchanged. No GPU-memory claim follows solely from these counts; measure actual hardware when available.

Reproduce the deterministic synthetic A/B fixture (no network):

```sh
python examples/scene3d/blender/make_instance_fixture.py duplicates.glb
python examples/scene3d/blender/share_meshes.py duplicates.glb shared.glb
python examples/scene3d/blender/render.py duplicates.glb original-render --engine cycles --size 512 --samples 8 --view oblique --no-denoise
python examples/scene3d/blender/render.py shared.glb shared-render --engine cycles --size 512 --samples 8 --view oblique --no-denoise
```

The fixture reads the pinned RustMap CC0 model registry (Kenney oak, house, sedan and streetlight), verifies its recorded source hash/licence, and assigns explicit synthetic positions, scale and rotation to each. It is not a native OSM tile or measured tree survey. In Blender 4.3.2 CPU testing, the 97 objects and 39,666 source faces remained unchanged, while their unique mesh datablocks went from 97 to 5 and stored faces from 39,666 to 3,496. GLB storage was 4,361,332 → 401,184 bytes. Same camera, raw 8 samples, 512×512 images differed at only two pixels (no claim of bit-identical ray tracing). Blender's reported internal peak memory went 58.67 → 37.10 MiB on this specific fixture. Rendering time was essentially unchanged; no GPU or performance claim is made for native forest scenes.

## Instancing and eventual UI integration

The current RustMap GLB exporter emits one baked mesh with material groups; this deliberately preserves geometry but does **not** make new instances out of that mesh. `share_meshes.py` leaves that native single-mesh export unchanged. In `src/engine/scene_assets.rs`, `emit` transforms every registry vertex into world Mercator coordinates, and procedural foliage additionally generates distinct per-placement geometry, color and UV from a deterministic seed. In `src/engine/live_scene.rs`, `export_with_reference` clips triangles to tile bounds, computes normals and converts vertices through the nonlinear WGS84 ECEF/ENU frame before bundling by material. This means an apparent repeated tree or car cannot be safely back-fitted to a common local transform. Blender's glTF importer supports `EXT_mesh_gpu_instancing` as shared mesh data. A next step is an explicit asset-instance sidecar created at placement time (registry asset/LOD, palette/material identity, seed, transform and source attribution), preserving the existing triangle path. The native exporter may reuse a complete rigid template only when its final per-node geometry and geospatial transform can be proven equivalent; clipped instances, non-affine geographic projection and seed-varied vegetation require their original unique geometry or a separately labelled local-planar experimental export. Keep independently shaped buildings/roads/relief untouched. Record source attribution and synthetic-object flags; verify counts and silhouette equivalence before replacing the baked path. This avoids trying to infer object identity from triangulated output. The current comparison reports source faces, object count and unique meshes rather than claiming memory savings.

The local CLI establishes a fixed local scene manifest, controlled Blender subprocess, private job directories, deadlines and independent cache identity. The embedded local RustMap editor uses a fixed native GLB job, bounded scheduling and local operator perimeter. A public or multi-user Blender backend would require a separately designed authentication/authorization boundary, resource scheduling, verified GPU discovery and cache eviction. Compare same exact world bounds and scene revision; preserve existing RustMap renderer as default. The current Live3D endpoint only supports zoom 11–22, so this experiment does not override zoom acceptance or resolve detail missing from upstream geometry.

## Official references

- [Blender GPU rendering devices](https://docs.blender.org/manual/en/4.2/render/cycles/gpu_rendering.html)
- [Blender glTF import/export and instancing](https://docs.blender.org/manual/en/4.2/addons/import_export/scene_gltf2.html)
