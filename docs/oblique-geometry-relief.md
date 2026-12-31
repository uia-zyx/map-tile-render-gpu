# Experimental synthetic roof mesh displacement (PNG)

Optional API query: `geometry_relief_cm=0..30`, default 0. Active only at
z19–22; lower zooms retain the existing fast path. Available on server PNG
raster and CPU raytrace modes, not Live GLB. This is separate from the
existing PBR/RT material normal, height-parallax and roughness shading.
The CPU atlas uses the verified, bundled CC0 Poly Haven
`roof_tiles` and `concrete_wall_005` height/AO derivatives, height in the red
channel (source checksums and licensing in `material_assets/manifest.json`).
It is a synthetic material geometry feature, never a measured elevation or
a reconstructed satellite roof.

Scope is deliberately narrow: source or operator explicitly supplied,
uncapped building roof heights, material-specific Tiles or Concrete faces
with a positive texture strength, original roof-tagged geometry inclining
less than ~53° from horizontal. No inferred-height buildings, walls,
alpha-tested foliage, draped/measured terrain, textureless faces,
source-imagery roof projection/NoData, unknown roof material, or fake DEM
preview are displaced. A roof without eligible faces remains unchanged.
Paved ground is excluded because altering the measured terrain datum would
conflate subpixel material relief with the source DEM.

The mesh subdivides each eligible triangle uniformly into 9/16/36/64
triangles at z19/20/21/22. Building-local physical UVs are interpolated and
the licensed height field is sampled at a subdivision-scale mip. Interior
vertices move down only, converting the capped real-world depth to local
Mercator metres; no vertex exceeds the source roof envelope. Depth is
limited by the request, 30 cm absolute cap, 20% of conservative roof
clearance and the smallest subdivision altitude to avoid extreme geometric
folds. All original triangle boundary points are **exactly pinned** by
canonical interpolation. This prevents cracks or tile-boundary discontinuity
even with inconsistent adjacent tessellation and UV charts. The deliberate
tradeoff is tapered relief at internal source triangle boundaries, and coarse
large source triangles may show only low-frequency height structure. It is
not an adaptive dense global micropolygon system.

Mesh construction is atomic. If it would add more than 48,000 triangles or
cross the original 180,000 triangle budget, the source remains unchanged and
the opt-in request returns HTTP 422 with an actionable diagnostic. It does
not silently accept reduced-detail geometry or publish differently relieved
cache tiles. Untouched face material, imagery, drape and foliage sidecars
are preserved. Legacy flat shadow geometry retains the exact outer-source
envelope; real geometry/RT shadow maps can evaluate the subdivided vertices.

Cache identity separates the active knob and hashes the exact licensed
height-map bytes. `x-map-3d-geometry-relief` reports requested cap and actual
source-face/added-triangle counts on cold successful render; cached results
identify requested mode but do not claim counts that weren't stored.
Below z19 it explicitly reports inactive. GPU and RT consume the same
subdivided mesh, but their actual hardware and HTTP integration must be
validated on the integrated build; the isolated proof uses the native CPU
reference plus actual licensed atlas samples.

Example: `/tiles3d/22/<x>/<y>.png?geometry_relief_cm=15`. For isolating true
geometry from the existing raytrace material parallax, use
`renderer=raytrace&ray_relief=0&geometry_relief_cm=15` and
`light_quality=0`. Use a smaller cap or turn the knob off to return to the
unmodified fast mesh.
