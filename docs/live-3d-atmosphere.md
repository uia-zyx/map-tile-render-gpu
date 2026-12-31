# Live 3D lighting and weather
Live viewer settings update the existing GLB, preserving orbit position and
model request identity. Day/night and hemisphere sky/ground light are real
Three.js lights. Directional shadows use a bounded PCF shadow map; map size
0 = disabled; 512, 1024 or 2048 subject to the live quality profile and adapter
limits. The directional depth map is regenerated only when needed, not during
orbit or an animation loop. Cartographic overlay primitives receive but do
not cast shadows. Intensity and PCF radius are user controls. AO is not
implemented for Live 3D and remains a native PNG-only capability.

Clouds are a seeded translucent world-plane texture; weather fog is Three.js
distance fog. Rain and snow are bounded seeded static particles drawn as
line segments or points, maximum 768 and reduced in performance mode.
No live meteorological data, animation loop, actual cloud shadow projection,
physical accumulating snow or snow/water simulation is provided. Scene weather
and seasonal grading are illustrative. Season alters green-dominant vertex
colors only, restoring original values when returning to summer. The original
color backup is capped at 3 million floats (12 MiB) and textured geometry is
excluded. Cloud/particle resources and shadow targets are disposed on model
change/unmount. Texture resources follow the existing model cleanup.

The shared viewer uses the native GLB/3D Tiles endpoints. `imagery`,
`imagery_opacity` and `imagery_blend` are forwarded only when a source is
selected, so imagery changes reload the GLB and lighting/weather changes
do not. The original georeferenced raster need not be recolored. This is not
a satellite photo simulator or a representation of actual atmospheric
conditions; the server's PNG camera/sensor effects differ from the live display.
