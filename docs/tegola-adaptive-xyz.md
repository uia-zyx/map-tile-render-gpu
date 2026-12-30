# Adaptive complete-source XYZ cache (opt-in)

The current ordinary Tegola vector cache and standard public MVT/MapLibre
routes remain unchanged. Set `MAP_TEGOLA_ADAPTIVE_XYZ=1` before compiling
and activating a new managed project to try the adaptive profile for
unscheduled native complete line/polygon geometry. In the regional example,
put the variable in `examples/.env` (or explicitly pass an additional
Compose `--env-file`) and restart the renderer. Setting it to 0 restores the previous compiler choice
for new generations; active immutable generations retain their own contract.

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
