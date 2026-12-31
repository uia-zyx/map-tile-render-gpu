# V17 geometry-occluded volumetric sunlight

The CPU BVH ray renderer may pass its real geometry visibility callback to
`RayAtmosphere::shade_with_visibility(point, linear_rgb, visibility)`.
The callback casts the selected sunlight ray from an actual world XYZ
volume sample and returns whether that ray reaches the sun; it must
propagate the renderer's bounded BVH work error. This is separate from
the normal surface-shadow ray.

Cloud direct scattered sunlight multiplies actual geometry visibility
and the existing optical depth to the sun through the same density.
The weaker diffuse term is attenuated but not eliminated; ambient
radiance remains. Fog uses a physically height-stratified ground layer
(exponential 35 and 260 m scales), with eight nonuniform optical
steps concentrated near the actual geometry hit. Direct fog scattering
is reduced by fog optical depth along the sun ray, the same cloud
transmission and actual geometry visibility. The view transmittance
does not change when a light ray is blocked. Shadowed fog therefore
remains present but receives less illumination.

Visibility queries evaluate globally aligned projected XYZ cell centres,
with request-local cache capped at 65,536 entries; it renews on saturation.
Cloud view caches segregate geometry visibility and non-geometry paths.
Fog geometry context is bounded to 600 m physical vertical distance
from the hit; the more distant atmospheric layer still scatters light
but does not issue arbitrary expanded-geometry queries. Cloud geometry
visibility is limited to the loaded mesh, not a global terrain database.
The geometry source halo must account for local oblique view displacement
and the selected solar projection within the existing query cap. No
hardware RT, full multiple scattering, or off-tile global shadow parity
is claimed. Raster weather retains its approximate non-geometry path.
Clear summer is exact identity and performs no atmosphere visibility query.

Native 38 focused tests pass: geometry visibility changes direct fog
radiance but not extinction, leaves ambient, propagates work errors,
clear skips queries, prior cloud, seam, solar and height tests.

Actual native CPU BVH proof, 512 square, 42 triangles (four separated
48-m-wall blockers, oblique camera tilt45/azimuth315, dawn sun, fog65).
Identical geometry and surface shadow disabled for both comparisons:
* Without volume geometry rays: BVH work 4,300,816; 659 ms warm.
* With actual volume geometry rays: work 8,891,268; 2,321 ms.
* 102,066 pixels differ, 58,627 have a channel difference of at least
  5 levels and maximum 9. Dark fog-shadow bands extend behind blockers
  while illuminated gaps remain. Sunset reverses the geometry visibility
  and daytime shadows shorten. Daytime 8,109 changed pixels, max 13.
These are synthetic geometry with real CPU PBR/BVH visibility and volume
integrals, not user-region performance or a physical GPU measurement.
