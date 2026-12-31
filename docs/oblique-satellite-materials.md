# Natural optical-style materials (experimental)
This is a generated map scene, **not an observed satellite image**. Even when rendered
from real OSM geometry and DEM, colors and texture details are modeled rather than
measured reflectance. Do not use the generated visual as evidence of real surface
conditions, vegetation, building materials, or water appearance.

The GPU path now uses muted natural-color surface reflectance, globally seeded
nonperiodic terrain variation and ground sampling at projected-metre scales.
Water uses dark reflection and angle-dependent specular light, without periodic
wave stripes. Vegetation canopy and ground are distinguished, roof tint varies
spatially, and fine detail fades at coarser ground sampling distances.

Three actual CC0 Poly Haven photoscanned material sets (aerial grass/rock,
forest ground and roof tiles) provide diffuse, tangent-space OpenGL normal and
roughness channels. The checked-in derivative pack is 256px per map, with
source URLs, original 1K MD5/SHA-256 and derivative hashes in
[src/engine/material_assets/manifest.json](../src/engine/material_assets/manifest.json).
Texture arrays initialize once per device; nine mip levels average diffuse in
linear light and renormalize tangent normals. Rotated sampling, blending and
globally anchored coordinates reduce visible repetition. The compact array is
designed for mapping scale; close-up photorealism requires higher-resolution
data and geometry. Roof imagery is illustrative; it does not identify real roof
material. No network request is required while rendering.

References: [NASA true-color interpretation](https://science.nasa.gov/earth/earth-observatory/how-to-interpret-a-satellite-image/),
[NASA sunglint](https://science.nasa.gov/earth/earth-observatory/the-science-of-sunglint-84333/),
[USGS high-resolution orthoimagery](https://www.usgs.gov/centers/eros/science/usgs-eros-archive-aerial-photography-high-resolution-orthoimagery-hro),
[Poly Haven CC0](https://polyhaven.com/license).
These references guided the visual appearance; no NASA/USGS imagery is
embedded or passed off as the rendered output.

Native proof: `cargo run --example oblique_pbr_demo -- OUTPUT`.
The example measures texture-enabled and disabled modes, changes the water
material, and compares independently rendered child tiles against a metatile.
GPU driver precision can create isolated edge pixel differences. Server crops
within one metatile are byte-identical by construction. The shader change
requires a new PNG cache lineage/version when integrated into the server.
Hardware throughput has not been measured. Explicit software Vulkan runs
are validation only and must not be interpreted as physical GPU performance.
