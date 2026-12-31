# Hit-aware volume integration for CPU BVH rendering (V15)

The experimental CPU ray renderer can invoke the prepared
`oblique_weather::RayAtmosphere` at each covered geometry hit in **linear**
RGB before antialiasing resolve. The caller must not then apply the old
raster image weather pass a second time. Clear summer weather returns
input linear RGB exactly; no-data stays transparent in the ray renderer.

The world-space BVH intersection is used as the lower endpoint of the
camera's actual cloud and fog ray. Projected Z is converted to physical
metres using the local Web Mercator latitude scale. A surface inside the
cloud slab clips its volume integral; a surface above the cloud or fog
slab is not obscured. Ground/surface cloud transmission integrates the
same density starting from the actual hit along the selected sun line.
The sun direction and spectral coefficients follow the shared
`Lighting::solar()` presets including dawn, bright daylight, and sunset.

Below the cloud slab, points sharing the same projected camera line have
the same cloud integral. The implementation therefore lazily caches
**integrated physical view rays and distinct sun rays** on globally
anchored world lattices (2 pixels at regional scale). Bilinear interpolation
of these ray integrals is an acceleration approximation. The request-local
caches each cap at 32,768 entries; uncached results use the same calculation.
Cloud intersections above the base use direct clipped ray integration.
The fog uses real exponential altitude density, coherent world-position
variation and eight bounded Beer–Lambert optical steps between the actual
hit and fog ceiling. Brightness includes a directional fog transmission
approximation. Clouds use eight camera steps, three sun steps per visible
sample and eight steps for surface-sun transmission. Night, fog, rain,
snow and seasons retain coherent behavior. For overlapping fog/cloud slabs
the ordered composite is approximate; multiple scattering, meteorological
observations, geometry-induced cloud scattering, and hardware RT are not
claimed. The direct/ambient fraction of surface illumination remains an
approximation of the shaded RGB passed by the ray renderer.

Native proof: the actual V12 Monaco z11 clear terrain PNG independently
replayed on its **reference plane** produces much more clearly resolved cloud
lobes from the finer physical-ray lattice; this does not assert real DEM
hit depths. A separate synthetic height-band sample (0/600/1500/3500m)
shows the expected removal of fog and cloud occlusion with altitude.
Actual CPU 256² reference-plane replay on the shared machine: cloud
650 ms, fog 73 ms, clear 12 ms including RGB conversion; synthetic height
bands 608/83/13 ms. These are native volume-only times, not complete server
or physical GPU timings. Focused native tests verify clear identity,
altitude clipping, actual same-density solar paths, selected dawn/sunset
shadow variation, global cache seam, prior halo/sibling and nodata tests.
