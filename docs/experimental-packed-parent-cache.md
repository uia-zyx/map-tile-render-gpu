# Experimental indexed parent-cache pages

The optional `packed-parent-cache` Cargo feature enables a lossless FlatGeobuf indexed sidecar for strict managed regional parent pages. It is not MVT and does not change standard MVT export. The normal raw parent pages remain the authoritative fallback; complete native coordinates, typed properties, source order and GEOS membership are preserved. No child SQL is issued in strict mode.

Opt in only with a build containing that feature and `MAP_POSTGIS_PARENT_PACKED=1`, using managed unlimited parent disk and strict policy. Without the feature/setting the existing behavior is unchanged. Read selection requires z20 or higher, a sufficiently large page, and a selective bounding box; other requests use the established raw path. It is not enabled by default. Sidecars are written with the raw pages, before the manifest is published; a missing or invalid packed sidecar falls back to the independently verified raw page. Existing raw-only caches are still usable and are not rewritten in place.

Why experimental: an earlier broader selection threshold on a 36.1 MB public Tula OSM extract, native CPU renderer, 28 active style layers, 591 byte-identical independent PNGs, reduced z20 median 27.3→19.0 ms and z22 24.1→15.1 ms, and reduced warm logical cache bytes by 51%. But total mixed-workload CPU increased roughly 2%, and some concurrent tails were slower. Cold strict storage grew from 32.55 MB to 48.34 MB (+48.5%) and the first z15 request took 4.16 s instead of 3.75–3.79 s. Physical I/O was OS-cached during warm tests. These figures describe the broader experimental threshold, not a promise or benchmark result for the new z20-only selector. No physical GPU performance has been verified.

## Enable it using Docker Compose

Use the regional example (`examples`) with existing managed `regional-auto`, unlimited parent disk and free-space reserve. In `examples/.env.local`, set:

```dotenv
MAP_POSTGIS_PARENT_PACKED=1
```

Then, from `examples`, build and recreate only your existing renderer service (use `renderer-cpu`, `renderer-nvidia`, `renderer-cuda`, etc. if that is the already running service):

```sh
docker compose --env-file .env --env-file .env.local build renderer
docker compose --env-file .env --env-file .env.local up -d --no-deps --force-recreate renderer
```

The setting controls the build feature and runtime selection. Do not delete the database, project, cache directory or volumes. Old raw pages remain valid and are not automatically backfilled: packed sidecars appear when new dense parent pages are prepared; do not clear a working cache just to create them. Existing regional strict prerequisites must still be satisfied. Root Compose/external PostGIS cannot use this setting without a managed strict configuration; it fails explicitly rather than silently pretending to be packed. To disable, set `0`, rebuild and recreate; ordinary raw pages remain usable. Previously written sidecars are not deleted automatically. In `/healthz`, check `postgis_query_cache.parent.disk` fields `packed_enabled`, `packed_hits`, `packed_read_bytes` and `packed_errors`.

## Exact z20+ paired HTTP audit

Public Tula OSM PBF SHA-256 `c59c7a27e4038981b93caca6c72b1e727df3ab760fc0b8b4642ebbdc793ab142`, native CPU renderer, 28 active style layers. [Actual A/B/A run](https://github.com/uia-zyx/rust-map-studio/actions/runs/52549116614) returned 591 exact independent PNGs, no partial/mismatched tiles. All warm requests had zero SQL. The candidate selected exactly 100 packed pages (50 z20 and 50 z22), none below z20. Warm p50/p95: z20 13.63/13.70 ms vs baseline A 19.86/20.13 and B 19.73/22.35; z22 10.26/10.93 vs A16.46/16.94 and B16.73/17.27. Mixed 190 requests with 1–16 clients: wall 9.815 s vs9.944/9.961; CPU18.662 s vs18.852/18.988; logical read bytes decreased16%; peak cgroup memory407 MiB vs385/413. Some 16-client tail latencies increased (candidate p95 748/738 ms vs723/723 and689/738 in the two mixed rounds). Cold preparation wall3.174 s vs2.967/2.959; disk writes48.34 MB vs32.55 MB (+48.5%). Four corrupted packed reads failed closed and produced three byte-exact PNGs through raw cache without SQL. These are isolated hosted CPU measurements, not guarantees on production hardware.
