# Adaptive complete-source XYZ cache

The current ordinary Tegola vector cache and standard public MVT/MapLibre
routes remain unchanged. New managed projects use the adaptive profile by default for unscheduled
native complete line/polygon geometry. To select the previous compiler
choice for new generations, set `MAP_TEGOLA_ADAPTIVE_XYZ=0` in the Compose
environment or `examples/.env` (or explicitly pass an additional Compose
`--env-file`) and restart the renderer. Existing active immutable generations
retain their own contract.

**Experimental lower-zoom complete parent packing:** set
`MAP_TEGOLA_ADAPTIVE_MIN_ZOOM=8` (valid values 8–12, default 12) to
let newly prepared generations consider the existing bounded Go spatial
packer for lower-zoom native overzoom page requests. The chosen value
becomes part of the generated immutable source SQL; existing cache files
are not silently converted. The same 32 MiB estimated work, feature-size,
page, parent and consumer limits remain unchanged. Larger sources still use
the existing weighted SQL pages; no extra SQL query or database index is
introduced. This does not change ordinary direct/public PBF routing or
scheduled geometry and should be measured on the operator's data before
lowering the default.

* One restricted PostgreSQL query materializes full source geometry and its
  authoritative projected properties. For z≥12 and a bounded estimated
  complete result, Go packs the full rows using Tegola's existing MVT codec.
* Sparse/overlapping features remain in the best bounded weighted parent.
  A spatial split is selected only when a conservative estimate predicts
  worthwhile child reads; complete crossing features remain at an ancestor.
* Larger/broader sources use the existing bounded dynamic weighted SQL
  page packer in the **same query**, not a second source fetch. Scheduled
  source simplification retains its previous frozen SQL semantics.
* Physical descendants are normal XYZ file keys in a generation-bound
  native source namespace. Root ownership and local overflow are authenticated
  by one atomic parent receipt. Existing per-feature, page, parent storage,
  geometry and consumer admission limits remain in force.
* Multiple selected source groups at the same anchor keep the existing
  verified ordinary batch when it fits. Adaptive single-group acquisition
  never supersedes a previously published ordinary group; capacity fallback
  can still use the same complete-source page profile.
* No duplicate durable aggregate is written. Warm/restart reads use the
  receipt and conservative source envelopes, with the existing validation
  and singleflight. Existing project generation identities and cache files
  are not rewritten or deleted.

The private complete-source representation is not public clipped MapLibre
MVT; the ordinary public detailed PBF/Tiles API remains available for
compatible standard sources. An isolated real-source experiment has
materialized standard geometry-only PBF from the authenticated complete
cache offline using the existing native GEOS/geozero encoder (22 exact
nonempty comparisons with the independent complete-source oracle). It has
not yet been wired into the production public MapLibre route, and does not
claim compatibility for styles requiring native labels, masks or other
unsupported effects.

The experiment compares actual public OSM source data, identical typed
attributes and geometry, cold/warm/restart, one/eight clients, disk bytes,
independent native RGBA and ordinary standard PBF. Physical GPU performance
is not inferred from hosted CPU tests.
