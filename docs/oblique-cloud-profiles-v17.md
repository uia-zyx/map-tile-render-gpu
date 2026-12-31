# V17 procedural cloud profiles

Explicit stable `CloudType` discriminants:
`auto=0`, `cumulus=1`, `stratus=2`, `cirrus=3`, `cumulonimbus=4`.
Use `CloudType::from_name`, pass the chosen profile to
`RayAtmosphere::new_with_cloud_type` or `apply_with_cloud_type`,
and include its byte in the derived render-cache identity. Existing
`WeatherOptions` and constructor/apply wrappers retain the Auto default.

The profiles modify actual density morphology, vertical limits,
extinction and horizontal scale, not a color filter. Physical bounds
are metres above the scene reference surface, not measured sea-level
cloud bases:
* Auto: 500–4600 m, coherent local cloud bases/ceilings vary with
  the continuous weather field. Rain/snow Auto uses the storm profile.
  This first implementation is a variable single density region, not
  independent multiple simultaneous cloud decks.
* Cumulus: 650–3300 m, irregular eroded mid-scale bodies.
* Stratus: 220–1100 m, broad relatively low flat density layers.
* Cirrus: 5200–8500 m, lower extinction, horizontally elongated fine density.
* Cumulonimbus: 450–6500 m, thick, variable vertical towers and
  stronger extinction; actual self-shadow drives darker cores.

All profiles use coherent world-periodic density and their own bounded
camera/sun integration; same-density sun shadows and actual hit clipping
remain. The profile does not expand geometry source queries to 8500 m;
geometry visibility is limited to loaded BVH context. The cloud model
remains schematic procedural meteorology, not a weather observation or
multi-scattering simulation.

39 native focused tests pass, including distinct profile physical
bounds/extinction, visibly different native raster outputs, clear
summer identity for explicit cirrus, prior geometry visibility/solar/
halo/seam tests. Native comparison uses the same actual z11 V15 clear
DSM mosaic (512 square), nadir, intensity85, seed42. The companion
hit-aware 256-square replay is on its reference plane, not a complete
new native HTTP render or measured per-pixel physical cloud observation.
