# Tegola-only vector cache cutover: required gates

This removal candidate is **not a released activation**. The preserved `old` branch is the rollback reference; never delete existing imported PBF, PostGIS databases, external MBTiles, raster sources, projects, or cache directories during checkout/upgrade.

## Changed contract

Managed regional layers require a verified active Tegola generation. If absent or invalid they fail explicitly at every zoom, without parent/child SQL fallback. An independently configured external PostGIS source remains a direct query provider (request-local grouping allowed, no persistent internal vector or prepared-scene cache). Legacy cache preferences are ignored without modifying their files. Raster source cache and immutable lineage-guarded final PNG cache remain independent. Tegola physical keys and all validation/coalescing remain in the new runtime, not an old dual-cache implementation.

## Retirement and replacement matrix

| Retired internal parent/raw/scene tests | Mandatory replacement |
|---|---|
| Parent bands, demand, exact child, warmup/background and strict projection/density tests | Tegola same-key leader/waiter, bounded queues, sparse physical tiers, real SQL counts, restart reads, dense fixture and all native PNG/PBF proofs |
| Legacy packed/raw corruption and policy toggle | Tegola digest/manifest generation guards; native SQLite external MBTiles validation remains separate |
| Old composite lineage benchmark | Current generation pointer/revision, fresh rejection not evicting valid PNG, immutable source/PNG restart tests |
| Old live cache mode endpoint/UI | Managed no-active fails closed; explicit external direct repeat remains exact; legacy preference unchanged; new status panel and activation workflow |

## Deliberate unresolved release gates

The `regional-direct`, `regional-example`, and `managed-source-groups` workflows now call the strict regional activation fixture on unmodified saved stock styles at physical cap22 and logical region14. They assert every PostGIS leaf compiles, actual selected map/revision and source generation, bounded actual producer SQL, no direct SQL, repeated encoded bytes without new queries, region DB/volume identity, and retain every previous native PNG/WMS, real label/symbol/layout, genuine import/provenance and mobile data UI assertion. The direct/GeoJSON/WKB/batch oracles use a separate explicit read-only externalized catalog from the *same* imported data and unchanged predicates/styles; no fallback is permitted. The geometry-only MVT case independently checks selected clipped building membership and an empty contradictory filter. `pg_stat_statements` is enabled only on disposable CI databases. The old selection/parent-specific DDL is removed, not direct-group, dense geometry, or SDK source tests.

These workflows must now fail, rather than claim success, where full actual project compilation/readiness, geometry buffers, WMS viewport support, higher precision or dense producer coverage is incomplete. In particular there is a known bounded worker lifecycle limitation: nine concurrent saved palettes plus controls exceed the current four-worker default/eight-worker hard cap if idle cross-project helpers are never evicted. Do not silently remove palettes or loosen geometry/security assertions to pass. Actual active regional native/browser, all styles, mixed source/raster, WMS, restart, query budgets and dense/fidelity proof remain mandatory after manager/compiler changes. The local no-fallback fixture and compile checks do not establish active Tegola rendering or speed. This isolated candidate must not become main before the independent live regional native/browser, dense and fidelity gates pass.
