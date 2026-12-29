# Кеш проектных PNG: устранение повторного рендера WMS

## Причина

WMS допускает до 128 операций layer×tile. Прежний проектный LRU на 64
записи не вмещал даже карту 512×512 из 18–19 видимых слоёв: четыре
пространственных тайла требуют 72–76 записей. Немедленный повторный
запрос вытеснял часть своих исходных тайлов, включая дорогостоящие
растровые GDAL операции.

Реализация увеличивает проектный предел до 128 записей, но отдельно
ограничивает ёмкость выделенных PNG-буферов: 16 МиБ на снимок проекта,
64 МиБ совместно на все проектные снимки, включая вытесненные, ещё
удерживаемые выполняющимися запросами. Корневая карта имеет независимый
предел 256 записей/64 МиБ. Считается `Vec::capacity()`, в том числе
консервативный повторный учёт разделяемых буферов. Это бюджет кеша, не
глобальный предел RSS сервера/геометрии/активных ответов. При недостатке
общего бюджета снимок может вытеснить только собственные LRU записи
или не кешировать результат; чужие проектные данные не вытесняются.
TTL 30 секунд, отсутствие кеша для пользовательских style overrides,
ключ (слой, XYZ, backend) и изоляция активных снимков сохранены.

## Контролируемое локальное сравнение

Один инструментированный debug-бинарник CPU (не release и не физический
GPU), одинаковый реальный previous regional fixture OSM PBF-derived GeoJSON + Copernicus
DSM, один и тот же активный стиль, 512×512 XYZ-выровненный WMS, четыре тайла.
Четыре последовательных свежих сервера чередовались 64→128→128→64,
с одним немедленным повтором после холодного запроса. Инструментация
временная, не включена в поставляемый сервер. В диагностическом A/B
байтовый предел считал длину PNG; итоговая реализация строже и считает
выделенную ёмкость, отдельно проверенную тестами/HTTP. В таблице приведены
секунды стены и число попаданий из 72/76, а не суммы потоков.

| Zoom | LRU | Cold 1/2, s | Repeat 1/2, s | Repeat hits 1/2 |
|---|---:|---|---|---|
| 16 | 64 | 15.965 / 13.295 | 9.866 / 14.892 | 14/72 · 33/72 |
| 16 | 128 | 15.015 / 18.361 | 3.441 / 1.783 | 72/72 · 72/72 |
| 18 | 64 | 17.293 / 18.572 | 20.786 / 24.080 | 27/76 · 32/76 |
| 18 | 128 | 13.563 / 18.955 | 4.420 / 7.171 | 76/76 · 76/76 |

Все восемь пар cold/repeat имеют одинаковые PNG и RGBA SHA-256 в пределах
одного масштаба. Для z16 cold+repeat каждой пары не превышал TTL 30 с,
медиана повторов 12.379→2.612 с (около 4.7×). У z18 старые повторы могли
пересечь TTL; его времена отдельно, не чистый эффект ёмкости. У новой
схемы все затребованные тайлы попадали в кеш при повторе на обоих масштабах.
Прежние повторы выполняли заново 7–8 GDAL растровых обработок, новые —
ни одной. Холодное время не заявляется ускоренным; нагрузка среды менялась.

Максимальный тест: 32 слоя, использующих реальные previous regional POI, упрощённые
точечные стили, 4 пространственных тайла. Локально 128 операций, cold
13.442 с, повтор 3.172 с, **128/128** попаданий, совпадающий PNG.
Тяжёлый диагностический вариант с 32 дублированными слоями зданий в debug
достиг 60-секундного WMS таймаута; это не подтверждает производительность
произвольной сложной карты на максимальном бюджете.

Суммы стадий отдельного первоначального базового z16 прогона (cold 9.992 с) (4 независимых пространственных workers,
не сумма wall time): GDAL raster ~9.90 с, hillshade ~5.75 с, CPU rasterize
~7.18 с, PNG ~5.14 с, WMS decode ~3.67 с, blend ~1.36 с, geometry ~0.47 с,
labels ~0.074 с. Это ориентиры только для данной debug-среды; реальной
PostGIS БД и физического GPU в локальном сравнении не было. Отдельные
интеграции PostGIS и программные Vulkan/OpenGL проверяются CI. Нужен
профиль физического GPU и release на целевой нагрузке. См. также
[локальный release-профиль CPU](performance-release.md).

## Проверки

`cargo test --locked tile_cache::` покрывает 128 записей, LRU pressure,
replace/expiry/drop, фактически выделенную ёмкость и общий конкурентный
бюджет. Проектные HTTP smoke-тесты проверяют независимость PNG-тайлов,
стили, смену активного снимка и рестарт. Лимиты WMS и export не изменены.

Дополнительный воспроизводимый HTTP-тест: `python tests/project_cache_http_smoke.py target/debug/map-tile-render-gpu` использует 32 слоя, локальный GDAL-растр и считает фактические вызовы `gdalwarp` (четыре холодных, ни одного при повторе); проверяет идентичный PNG, смену снимка и независимый проект. Время не используется как критерий ускорения, только ограничение TTL для валидности проверки.


## Persistent saved-composite cache (opt-in)

The default (off) is unchanged. For the regional example set these variables in
examples/.env (or root .env for the main Compose):

```dotenv
MAP_DISK_TILE_CACHE_MODE=read-write
MAP_DISK_TILE_CACHE_EPOCH=dataset-v1
MAP_DISK_TILE_CACHE_MAX_MIB=unlimited
MAP_DISK_TILE_CACHE_RESERVE_MIB=5120
MAP_DISK_TILE_CACHE_TTL_SECS=86400
```

Restart/recreate only the renderer; no PBF import is needed. The Compose default
MAP_DISK_TILE_CACHE_DIR is /app/projects/.tile-cache-v1, persisted by the existing
projects bind mount. In native/direct runs set an explicit path whose parent
exists. The cache creates a private directory (0700 on Unix) or accepts an empty
private directory. A marked directory is required for subsequent reuse. One
renderer may own a directory at a time; it is not a shared cluster cache. Use
separate cache directories for multiple renderers. If a Windows/shared mount
cannot represent private Unix permissions, use a protected WSL filesystem or
an operator-mounted private volume. An I/O error or lock conflict logs a warning
and disables persistent storage rather than taking down the map server.

- off: no persistent final PNG cache; active Tegola vectors remain authoritative.
- write: saved versioned-project composite requests always fetch fresh dynamic
  sources (including raster warp and PostGIS), write complete PNGs, never read
  the RAM or disk final PNG. Managed vector requests continue reading the immutable Tegola generation; no forced SQL refresh. Write-only remains live even
  if its persistent storage is unavailable. Local vectors are the loaded project
  snapshot; this does not continuously re-read original vector files.
- read-write: read complete PNGs from disk only within the configured TTL,
  source fetch and native render on a miss. Existing explicit fresh retry
  bypasses both reads and removes the exact prior persistent entry first for mutable external/raster data; frozen Tegola fresh requests are rejected before eviction.
  A degraded cache disables reads after an entry could not be removed.
  TTL is time since insertion, not time since last view. Never silently extend
  the TTL by warming a RAM cache from disk.

The initial scope is **saved versioned projects**, ordinary shared composite XYZ,
CPU metatiles, and ZIP when it uses saved-composite PNGs. WMS scale-specific
rendering, independent layer PNGs, vector MVT, root demo and draft overrides
retain their existing cache behavior and are not persisted by this feature.
Partial recovery results and errors are never persistent entries. Strict exports
never reuse partial results. A complete previously cached tile may be shown until
its TTL expires; use live/write mode when immediate source freshness matters.

The namespace depends on exact renderer executable/configuration, backend,
project and current revision, materialized style/filters/order, selected source
endpoints/roles (no stored passwords), file metadata and operator source epoch.
A save or rollback starts a distinct namespace; out-of-band source updates or
changes to database grants/service configuration must rotate the epoch (e.g.
dataset-v2) when activating a changed source, or use live write mode. Existing
projects without a valid revision do not use persistent storage. The epoch is an
operator-chosen source-version label, not a credential. External data changes
are not automatically discovered; live mode remains available.

The quota is 16..16384 MiB (logical managed bytes, not filesystem allocation),
at most 8192 entries and 5 MiB per complete encoded entry. TTL is 1..86400 s.
Oldest insertion is evicted before writes. SHA-256 binds exact key and PNG;
temporary files are committed atomically, and corrupt entries become misses.
Cleanup only removes recognized managed filenames within the private marked
directory. Expired entries are removed on lookup, restart, or quota pressure.
Cache I/O is bounded; contention may skip a cache operation rather than waiting
for unbounded background disk work. No cache hit/faster-render guarantee for
arbitrary maps is made.

Studio: Data → Project settings → Render → Project disk cache. It shows the
current revision's entries and configured shared quota/TTL. **Clear current
revision cache** removes only managed entries for that project's current
namespace. It leaves source files, other projects and revision history intact,
and invalidates in-flight cache writers. Native POST
/api/projects/{slug}/cache/clear has the same scope and is disabled in public
viewer mode; healthz returns sanitized mode, quota and counters, not paths or
credentials. The existing public viewer remains non-persistent.

Background seed jobs, GPU metatiles, true same-footprint HiDPI and distributed
cache sharing are separate features, not implied by this disk cache.
