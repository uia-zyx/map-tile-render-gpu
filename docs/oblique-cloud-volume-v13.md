# Experimental native volumetric clouds V13

The server PNG weather pass uses an actual continuous procedural 3D density
field, globally periodic in projected X, varying in both horizontal position
and physical altitude. Cloud and overcast modes share a bounded slab
(950–3100 m reference altitude for cloudy, 650–2500 m for rain/snow).
Each ray integrates up to 12 depth samples front-to-back with Beer–Lambert
optical attenuation, per-sample four-step optical depth toward the directional
sun, a single-scattering phase approximation and ambient skylight fill.
Direct ground transmission is independently integrated through the **same**
density field along the same sun direction (10 steps); it attenuates an
estimated direct-light fraction rather than darkening the whole map.
Day/night use distinct ambient and direct radiance. Fog remains its own
atmospheric field. Rain/snow and seasonal grading are preserved.

This is genuine density ray integration, not blending two 2D cloud layers,
but remains a **synthetic native CPU** volumetric approximation. It is not
observed weather, a GPU volumetric dispatch, an atmospheric forecast,
a full multiple-scattering radiative transfer solver, or volumetric
precipitation physics. Horizontal positions use the globally aligned
Web Mercator chart; vertical ray displacement scales by local latitude.
Shadows project to the scene reference plane. The existing weather interface
receives the finished RGBA image rather than per-pixel physical height/depth,
so cloud/scene intersections, high mountain relief and tall roof shadow
offsets are approximate. No data are invented in holes; source alpha is
unchanged, transparent pixels are byte-identical. Clear summer weather is
byte-identical to input. The weather pass still runs after geometry
lighting and before the optional synthetic sensor response.

Cloud costs are bounded by globally anchored 8–512 pixel sample lattice,
8-pixel coarse minimum with one optional 4-pixel regional subdivision
(at 20–5000 projected m/pixel). Each coarse cell tests its center, while
shared edge midpoints are raymarched only for opacity, shadow or radiance
gradients above a fixed threshold. Horizontal octave fading follows the
actual lattice footprint; view/sun steps remain bounded with early extinction
exit. The seven-octave density combines large weather systems, cloud fields,
rounded smaller lobes and eroded edges. Tighter extinction transitions and
stronger sun/ambient contrast distinguish bright sides from shadowed cores.
The lattice anchors to absolute tile pixel indices even with halo not a
multiple of stride, so crops and independently rendered sibling tiles match
for identical input, scale, camera, seed and weather.

Native proof:
```
cargo run --example oblique_cloud_volume_demo -- proof [clear-Monaco-512.png] [clear-Monaco-night-512.png]
```
The broad demo base is synthetic, and optional actual clear Monaco 512²
server PNG is independently replayed through this **native production weather
function**, not a new complete server render. On the shared CPU machine
the initial V13 optimized 1024² test showed illustrative medians around 108 ms z5,
147 ms z8, 244 ms z10, 758 ms z12, 182 ms z16, 140 ms z18, 144 ms z20
(no physical GPU throughput claim; shared-machine timing varied). Final native
33 tests include true altitude variation and same-field sun integral,
clear identity, no-data/partial-alpha preservation, ordinary and
non-stride halo seam equality and independent refined regional halos.
The refined version costs more at regional scales (roughly 1–2 seconds on
1024² synthetic z10 with concurrent cloud work; roughly 0.16–0.59 seconds
on 256² native regional replay). It remains stylized and bandwidth-limited,
not photorealistic meteorology. Detailed z18 512² replay was about 50 ms.
Measure on deployment hardware before choosing a service latency budget.

Roll the derived 3D weather cache lineage/version when integrating, so old
2D layered weather images cannot be reused as volumetric cloud results.
