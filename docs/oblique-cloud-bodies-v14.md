# V14 cellular cloud bodies and lighting

An independently implemented weather density model, inspired by public
volumetric-cloud presentations, not copied from the proprietary engines.
The cloud field has bounded jittered cells on staggered rows (periodic in X).
Three overlapping independently shaped lobes per occupied cell give rounded
cores, a condensation base, different tops and variable cross-sections.
The existing true 3D multi-scale noise erodes the core and its edges. Storm
modes use wider bodies, more coverage and a larger background layer;
coarse-world LOD fades cellular detail into the original weather field.

The same density is integrated along the view ray and toward the sun.
Lighting uses a weighted dual Henyey–Greenstein phase, direct attenuated
sunlight and a bounded reduced-optical-depth diffuse term. The latter is a
simple approximate multiple-scattering contribution, not a physical
multiple-scattering solver. Cloud shadows use the same sun transmission.
No additional ray steps are introduced. This is native CPU weather, not
meteorological observations, GPU clouds or photorealistic cloud simulation.

Public design references consulted:
* Guerrilla, Nubis: Authoring Real-Time Volumetric Cloudscapes with the Decima Engine:
  https://www.guerrilla-games.com/read/nubis-authoring-real-time-volumetric-cloudscapes-with-the-decima-engine
* Frostbite, Physically Based Sky, Atmosphere and Cloud Rendering:
  https://media.contentapi.ea.com/content/dam/eacom/frostbite/files/s2016_pbs_frostbite_sky_clouds.pdf
* Epic, Volumetric Cloud Component:
  https://dev.epicgames.com/documentation/en-us/unreal-engine/volumetric-cloud-component-in-unreal-engine

Focused tests: 34 pass, including deterministic periodic X cells,
storm versus cloudy field, actual view/sun integral, halo/sibling equality,
clear identity and nodata alpha. Independent replay on actual V12 Monaco DEM
server PNG at z11 (256 square) produced distinct rounded bodies and projected
shadows at seeds 1, 5, 14 and 42. CPU time varied roughly 0.46–0.70 seconds
under concurrent cloud machine work. The replay is not a full V14 HTTP
server render; underlying DEM coverage/source quality is unchanged.
