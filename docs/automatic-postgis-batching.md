# Automatic PostGIS batching inside the renderer

**RU:** включено по умолчанию, без изменений стилей, групп, таблиц,
индексов или импорта. Обычный рендер карты и WMS пытается объединить
совместимые пространственные чтения. `MAP_POSTGIS_AUTO_BATCH=0`
отключает автоматическое объединение; явно созданные группы запросов
продолжают работать. `/healthz → postgis_query_cache` показывает фактические
счётчики объединённых запросов, завершений и безопасных откатов.

The renderer groups visible, selected catalog-bound PostGIS layers at the
same exact native request window, with the same registered source authority
(including DSN/role, table registration and geometry column), effective
feature-zoom selection and configured simplification tolerance. They can
have independently declared source aliases and independent typed filters,
styles, visibility, priorities and layer order. No authored query group is
required. Do not copy data into per-style physical tables.

Each 2–8-member group runs one bounded real SQL SELECT with native spatial
bounds, read-only transaction and existing parameter binding. SQL computes
membership for each exact typed effective filter; the renderer never
approximates DB NULL/collation/numeric comparisons from JSON. A common
feature-zoom predicate and simplification tolerance are compiled by the
same code used for individual reads. The full returned features are
partitioned into their original layer namespaces and existing source/epoch
cache quotas. Metadata and other independent source requests still use the
existing bounded pool/concurrency. A maximum of three retained unions
per composition limits SQL response payload to 3 × 6 MiB (8000 features per
union); prioritize explicit groups then larger savings. Unsupported
projections or excessive union size, metadata failure, different authorized
sources, distinct windows/selection/tolerance, drawing overlays, mask
styles and fresh retries and an active coarse polygon-area or line-extent SQL threshold stay on independent exact paths. Public viewer
does not auto-batch.

Both batched and independent catalog-bound render reads now use the same
deterministic canonical feature ordering (the existing explicit-group and
parent-cache ordering). Previously SQL reads without ORDER BY had an
undefined feature-internal order; ambiguous same-layer overlap ties can
therefore become stable in this release. The declared layer order, paint,
geometry, filters and visibility are unchanged. Cache contracts are
versioned; the tile disk cache already binds exact engine builds.
`MAP_POSTGIS_AUTO_BATCH=0` disables the new unions but retains this
deterministic ordering for equivalent independent tests.

Check `postgis_query_cache.auto_batch`, `batch_queries_started`,
`batch_queries_completed`, `batch_fallbacks`, and overall
`queries_started/completed` at /healthz. The actual PostgreSQL fixture
uses pg_stat_statements to verify 8→1 spatial SELECTs for eight thematic
layers, exact pixels with and without batching, same-window feature-zoom and
trusted simplification, source authority boundaries, caches, fresh retries
and dense fallback. The real regional CI also compares an unchanged Soviet
preset on a checksummed Tula PBF, cache disabled, with before/after timing
and renderer query counters. The test does not claim a fixed speedup for
every data distribution; larger unions on dense tiles can fall back. The
user's much larger PBF/physical GPU need a separate on-site measurement.

Single leaf rendering still has one exact spatial request. Existing aligned
native metatile source windows can use the same batching logic when a
composite request is already expanded; no arbitrary multi-tile or unlimited
region requests are introduced.
