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

## Blender inside RustMap Studio (opt-in)

The existing **3D Tiles → camera/render editor → Blender** section provides a single-centre-tile Blender preview in the existing map pane, without opening another page. It uses the saved project's native Live3D geometry (selected visible layer IDs, automatic saved/registered DEM and fallback height), not the separate panel, a loopback download, or a Docker socket. Normal 3D PNG and Live 3D remain unchanged. The preview camera is an illustrative orthographic Blender camera; it is not a georeferenced XYZ PNG layer and does not apply the current PNG imagery/weather/sensor effects. Missing geometry is not reconstructed by Blender.

Install Blender 4.3+ in the same execution environment as the RustMap server. Set an unguessable operator token (generate e.g. `python -c "import secrets; print(secrets.token_urlsafe(32))"`). In the server process environment set:

```sh
export MAP_BLENDER_ENABLE=1
export MAP_BLENDER_EXECUTABLE=/usr/bin/blender
export MAP_BLENDER_TOKEN='YOUR_RANDOM_OPERATOR_TOKEN'
export MAP_BLENDER_MAX_SIZE=2048
export MAP_BLENDER_TIMEOUT_SECS=3600
# Start RustMap normally with your existing configuration.
```

For a native Windows server use its absolute Blender executable path, e.g. `C:\Program Files\Blender Foundation\Blender 4.3\blender.exe`. For Docker, the existing Compose supports an optional pinned official Blender 4.3.2 Linux amd64 build. In your existing project or examples .env (do not commit the operator token), set MAP_BLENDER_SUPPORT=1, MAP_BLENDER_ENABLE=1 and MAP_BLENDER_TOKEN to a generated secret. The executable defaults to /opt/blender/blender in the container. Run the existing renderer service with docker compose up -d --build --no-deps renderer (or your selected renderer profile) after the first successful region import and startup. The archive is checked against the official SHA-256; no new service or page is needed. The regular image remains unchanged when MAP_BLENDER_SUPPORT=0; unsupported architectures fail explicitly. The initial optional download is about 369 MB. GPU access/driver support must also be set up and independently tested for that container; CUDA/OptiX selection is not evidence that a physical GPU works. No extra public port, Docker socket or host-loopback assumption is used.

Open a saved project, zoom z11–22, choose Blender in the existing camera/render editor and enter the operator token (only held in component memory; never URL/local storage). Select Cycles or Eevee, requested Cycles device, denoising, size, samples and Blender camera; press **Render map centre**. Result preview and download appear over the current map. Native GLB preparation uses RustMap bulk render admission; the external Blender process uses a separate single-job slot, not the Rust render permit. Cancellation during preparation waits for native work to finish safely, then does not launch Blender; during rendering it terminates the direct Blender child. Native geometry/transfer/PNG capacities remain explicit failures, not silent geometry trimming. Job timeout and max image size are operator-set. Only the latest job is kept in private temporary storage; a new job replaces a finished preview. The full timestamp-free source SHA-256, native DEM surface/grounding and actual Blender diagnostics accompany the result.

The normal server perimeter is a trusted-operator Host/Origin guard, not authentication. Therefore Blender job/status/cancel/image endpoints additionally require the explicit operator bearer token, scoped project and job ID; the configured server-side executable/embedded fixed script never comes from HTTP. Public viewer mode disables Blender. Use only a trusted local or appropriately protected HTTPS operator deployment. Blender receives a sanitized environment without server API/DB/token credentials. No separate page is required; the older offline and local panel tools below remain available for independent experiments.

## Experimental operator UI (opt-in)

Start RustMap normally, install Blender 4.3+ on the same host, then run:

```sh
python examples/scene3d/blender/panel.py --rustmap-port 8082 --job-root ./blender-panel-jobs
```

Open the exact `http://127.0.0.1:PORT/#token=...` link printed in the terminal. The token grants access only to this temporary local panel session; do not share it. The panel removes the fragment from the address bar and keeps it in the tab's session storage. No public listener, reverse proxy, RustMap endpoint, Docker socket or browser-level GPU execution is created. The ordinary RustMap renderer and Compose remain unchanged; stop the panel with Ctrl+C.

This separate Russian-language panel accepts a project slug (optional), XYZ tile coordinates, ordered layer IDs and DEM selector. Select **Cycles**, **Eevee** or compare both; choose an explicit requested Cycles device, image size, samples, orthographic camera and denoising. The local worker fetches the real project GLB, publishes its identified result, then the panel shows authenticated image previews, download links, source-face counts, render time, source SHA-256, actual Blender device diagnostics and cache-hit status. A requested GPU is not claimed to be available: unsupported devices fail instead of silently switching to CPU. The current panel does not expose PNG-only seasonal/weather/sensor effects or promise pixel-aligned georeferenced output. It does not create missing geometry or proxy instances.

Only one job can run at a time. On POSIX, the Cancel button kills the isolated subprocess group (worker, Blender and child processes), removes its unpublished staging directory and preserves completed cache entries. On Windows cancellation is explicitly disabled until a Windows process-tree implementation is validated; the job still has its configured per-engine deadline. The panel uses a new private session folder under the operator's `--job-root`; successful renders remain there after it closes. Cache reuse is limited to the session. `--max-glb-mib`, `--fetch-timeout` and `--render-timeout` may be set on the panel CLI; limits fail the whole job rather than trim objects. Use `--port` for a fixed loopback port if desired.

The local panel API authenticates every capability, status, cancel and preview request with an unguessable bearer token; mutating requests additionally require the exact panel Origin, and all requests require the exact loopback Host. The API accepts a closed JSON schema, only fixed worker scripts, and no arbitrary input/output paths or URLs. Cross-origin access and framing are disabled. This is **an operator-only local tool**, not a hardened public or multi-user render service. Never forward the port or expose it through a proxy. Use a private job directory not shared with other processes.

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

The local CLI establishes a fixed local scene manifest, controlled Blender subprocess, private job directories, deadlines and independent cache identity. The separate loopback panel provides authenticated local job submission, status, previews and POSIX process-group cancellation. Do not add a renderer switch to the normal online RustMap UI until a multi-user server-side worker contract also includes project-scoped authorization, bounded scheduling by free system/device memory without silent content omission, GPU discovery, verified device/driver identity and cache eviction. Compare same exact world bounds and scene revision; preserve existing RustMap renderer as default. The current Live3D endpoint only supports zoom 11–22, so this experiment does not override zoom acceptance or resolve detail missing from upstream geometry.

## Official references

- [Blender GPU rendering devices](https://docs.blender.org/manual/en/4.2/render/cycles/gpu_rendering.html)
- [Blender glTF import/export and instancing](https://docs.blender.org/manual/en/4.2/addons/import_export/scene_gltf2.html)
