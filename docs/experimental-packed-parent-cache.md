# Indexed parent-cache pages

The Docker build includes the `packed-parent-cache` Cargo feature by default. It enables a lossless FlatGeobuf indexed sidecar for strict managed regional parent pages. It is not MVT and does not change standard MVT export. The normal raw parent pages remain the authoritative fallback; complete native coordinates, typed properties, source order and GEOS membership are preserved. No child SQL is issued in strict mode.

The default `MAP_POSTGIS_PARENT_PACKED=auto` activates packed pages only with a compiled codec and strict managed unlimited parent disk. Ordinary or non-managed sources retain the existing raw path. Explicit `0` disables the codec globally; explicit `1` requires all strict prerequisites and fails clearly if absent. Read selection requires z20 or higher, a sufficiently large page, and a selective bounding box; other requests use the established raw path. It is enabled automatically for eligible managed deployments only. Sidecars are written with the raw pages, before the manifest is published; a missing or invalid packed sidecar falls back to the independently verified raw page. Existing raw-only caches are still usable and are not rewritten in place.

A broader earlier read selector was rejected because it slowed mixed workloads. The current z20+ selector trades a larger cold disk footprint for faster highly selective reads; see the exact paired results below. No physical GPU performance has been verified.

## Default and override using Docker Compose

The default root and regional Docker builds compile FlatGeobuf; no extra variable is needed. The regional example (`examples`) uses managed `regional-auto`, unlimited parent disk and a free-space reserve, so eligible sources use packed z20–22. Stock root Compose has parent caching off, so its normal external/local sources stay ordinary even though the feature is compiled. If a custom root deployment has a verified strict managed source, `auto` enables it there too.

To disable globally, put `MAP_POSTGIS_PARENT_PACKED=0` in `.env.local`; to explicitly require packed mode, use `1`. For an eligible running project, **Settings → Cache → Standard** disables packed reads/new writes for that project without a rebuild. Choose Compact or Server default to restore it. Selection is persisted independently of styles. A stored Compact preference is dormant when the server is disabled or unsupported; the effective mode stays Standard.

After changing the global setting or updating the image, from `examples` build and recreate only your existing renderer service (use `renderer-cpu`, `renderer-nvidia`, `renderer-cuda`, etc. if that is the already running service):

```sh
docker compose --env-file .env --env-file .env.local build renderer
docker compose --env-file .env --env-file .env.local up -d --no-deps --force-recreate renderer
```

The setting controls both build feature and runtime eligibility; `auto` and `1` build the codec, `0` does not. Do not delete the database, project, cache directory or volumes. Old raw pages remain valid and are not automatically backfilled: packed sidecars appear when new dense parent pages are prepared; do not clear a working cache just to create them. Existing regional strict prerequisites must still be satisfied. External or ordinary PostGIS is not packed under `auto`; an explicit `1` on a server lacking strict managed unlimited prerequisites fails rather than silently claiming support. To disable globally, set `0`, rebuild and recreate; ordinary raw pages remain usable. For per-project opt-out no rebuild is needed. Previously written sidecars are not deleted automatically. In `/healthz`, check `postgis_query_cache.parent.disk` fields `packed_enabled`, `packed_hits`, `packed_read_bytes` and `packed_errors`.

## Exact z20+ paired HTTP audit

Public Tula OSM PBF SHA-256 `c59c7a27e4038981b93caca6c72b1e727df3ab760fc0b8b4642ebbdc793ab142`, native CPU renderer, 28 active style layers. [Actual A/B/A run](https://github.com/uia-zyx/rust-map-studio/actions/runs/52549116614) returned 591 exact independent PNGs, no partial/mismatched tiles. All warm requests had zero SQL. The candidate selected exactly 100 packed pages (50 z20 and 50 z22), none below z20. Warm p50/p95: z20 13.63/13.70 ms vs baseline A 19.86/20.13 and B 19.73/22.35; z22 10.26/10.93 vs A16.46/16.94 and B16.73/17.27. Mixed 190 requests with 1–16 clients: wall 9.815 s vs9.944/9.961; CPU18.662 s vs18.852/18.988; logical read bytes decreased16%; peak cgroup memory407 MiB vs385/413. Some 16-client tail latencies increased (candidate p95 748/738 ms vs723/723 and689/738 in the two mixed rounds). Cold preparation wall3.174 s vs2.967/2.959; disk writes48.34 MB vs32.55 MB (+48.5%). Four corrupted packed reads failed closed and produced three byte-exact PNGs through raw cache without SQL. These are isolated hosted CPU measurements, not guarantees on production hardware.
