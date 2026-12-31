# Experimental terrain shadows
For meshes explicitly marked as DEM surfaces, the GPU PBR renderer now uses a
second offscreen directional depth pass. It projects actual opaque mesh triangles
along the shared sun direction, then compares depth during the color pass using
four bounded PCF samples. The nearest light-space surface occludes direct
illumination from both buildings and terrain. Ambient light remains present.
Night, flat CPU rendering and flat GPU reference scenes retain the existing
behavior; DEM CPU rendering does not synthesize terrain shadows.

The light-grid origin is globally snapped in Web Mercator; resolution depends on
camera scale and terrain height range. Independent metatiles with different
adaptive resolution or terrain extrema may have minor differences at edges.
The method is bounded by the supplied mesh and source halo; it cannot cast shadows
from beyond the loaded area, and does not model global terrain horizons,
volumetric clouds, transparency, or all-time astronomical sun positions.
The pass uses a 2048² physical GPU / 1024² software GPU cap, reduces resolution
when estimated overdraw would exceed a separate work budget, and disables the
pass if even 128² cannot meet the budget. The native result reports actual
shadow-map size and caster triangle count; a size of zero means no shadow pass.
Terrain culling must retain relevant sunward casters, not just visible surfaces.
No change to the CPU 2D renderer.

Run actual native comparison:
```
cargo run --example oblique_terrain_shadow_demo -- proof
```
The synthetic tessellated slope and physical roof/walls are rendered with and
without shadows; night images must be identical. Physical GPU performance
requires measurement on GPU hardware. When integrating into a server, change
the 3D PNG cache/shader lineage to invalidate earlier shadowless outputs.
