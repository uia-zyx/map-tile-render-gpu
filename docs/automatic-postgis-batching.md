# Automatic PostGIS batching for explicit direct sources

Direct external PostGIS may combine compatible authorized spatial queries in the same request. The exact DSN/role, registered table, bounds, geometry-selection and generalization contract must match; independently authorized catalog identities or incompatible filters/geometry options do not share data. SQL computes typed membership; no partial or invalid group result becomes a reusable source cache. Request-local grouping and bounded in-flight union sharing do not persist raw vector results. `MAP_POSTGIS_AUTO_BATCH=0` disables automatic grouping; authored groups retain their validated contract.

Managed regional projects require an active Tegola generation. They acquire a verified aggregate source tile through its own coalesced producer; direct query batching is not an implicit fallback. See [Tegola native cache](TEGOLA_NATIVE_CACHE.md).
