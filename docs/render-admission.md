# Очередь рендера / Render admission

Для всех проектов работает одна ограниченная очередь. Интерактивные запросы
XYZ, MVT, composite, metatiles, малые WMS, WMTS и OGC Tiles имеют приоритет
над экспортом ZIP, листами PNG/PDF и крупным WMS (более 2048 пикселей по
любой стороне, либо проекция отлична от EPSG:3857). Страница healthz и
запросы возможностей не занимают очередь.

| Переменная .env | По умолчанию | Диапазон |
| --- | ---: | ---: |
| MAP_RENDER_MAX_ACTIVE | 2 | 1–4; экспериментальный `auto` |
| MAP_RENDER_MAX_QUEUED | 32 | 2–128 |
| MAP_RENDER_QUEUE_WAIT_MS | 5000 | 100–60000 |
| MAP_RENDER_INTERACTIVE_BURST | 4 | 1–16 |

Значение `2` остаётся штатным: независимый тест CPU 2/4 не показал прироста пропускной способности. Экспериментальный `MAP_RENDER_MAX_ACTIVE=auto` допускает 2–4 по фактическому backlog и ресурсам; включается только явно. Отдельно `MAP_POSTGIS_POOL_IDLE_PER_DSN=auto` адаптирует сохранение 2–4 idle-сокетов; штатное значение 2. [Подробности испытаний](postgis-query-cache.md).

Один слот максимум для крупных задач; при двух и более слотах хотя бы
один доступен интерактивным задачам. Крупные задачи занимают не более
половины очереди. Внутри каждого класса строго FIFO; после заданного числа
допущенных интерактивных задач ожидающая крупная задача допускается, если
есть свободный крупный слот. При одном активном слоте резерва нет.

Переполнение: HTTP 429 + `X-Map-Error-Code: render_queue_full`.
Истекло ожидание очереди: HTTP 503 + `render_queue_timeout`.
Оба ответа имеют `Retry-After: 1` и `Cache-Control: no-store`.
WMS/WMTS сохраняют XML-исключения. Существующие ограничения источников,
таймеры рендера и экспортов, собственные форматы отчётов о неполном ZIP и
строгая проверка полноты PNG/PDF сохраняются; они не превращаются в
успешный пустой тайл. Слоты не прерывают исполняющуюся нативную работу:
отключение ожидающего HTTP-клиента удаляет его из очереди, а уже допущенный
рендер сохраняет слот, пока обработчик/производитель не завершится.
Уже действующие внутренние таймеры и ограничения нативных операций
остаются; timeout очереди не является гарантией немедленной отмены GPU/GDAL.

`GET /healthz` и healthz проекта: объект `render_admission` содержит
активные/крупные задачи, обе очереди, лимиты, число допусков,
отказов, истечений ожидания, отменённых ожиданий, суммарное время ожидания.
DEBUG логирует допуск, WARN — отказ с request_id, классом и длительностью.
Нет URL, координат, SQL, паролей и клиентских идентификаторов.

## English

The process-wide bounded scheduler prioritizes interactive tile/map requests
over ZIP, sheet and large/projected WMS exports, with FIFO within each class,
a single bulk slot, half the pending queue reserved against bulk flooding,
and a bounded interactive burst before eligible bulk work. Configure the
four settings above in optional `.env.local`; invalid ranges fail startup. Fixed `2` is the default. Adaptive `MAP_RENDER_MAX_ACTIVE=auto` (2–4) and `MAP_POSTGIS_POOL_IDLE_PER_DSN=auto` are explicit experiments, not automatic defaults. No throughput gain was established in the CPU 2/4-worker test.
At least one interactive slot is reserved when the active limit is two or
more. Queue saturation returns 429; expiry returns 503; retry after one
second and honor the typed error header. Queued client disconnects remove
waiting work; active native work is not falsely claimed to be cancelled.
Global admission counters are shown in `/healthz` for operations and
diagnostics. Existing rendering/time/budget guards and complete/partial
export semantics remain unchanged.

## Directional viewport prefetch

The Studio saved-composite map predicts up to five exact tiles around a
settled viewport: one neighboring tile per cardinal edge and one focal tile
at the next finer zoom (or a coarser tile after actual zoom-out, never below
z8). Pan direction prioritizes the leading edge. The first idle batch waits
for successful visible rendering and a 1.5 s quiet interval; after actual
navigation the delay is 500 ms. Requests are serial, with at most one
unsettled fetch even after abort, and successful exact keys are deduplicated
across zoom transitions within the same saved revision. Draft/fresh previews,
partial/failed visible renders, metatiles, hidden tabs and data-saving
connections do not trigger this work. Ordinary visible requests keep priority.
This is not a sweep of the surrounding world or a complete zoom pyramid.

Only the composite GET/POST route recognizes `X-Map-Prefetch: 1`. Its
process-wide admission class never enters either queue: it is skipped with
HTTP 429 (`prefetch_busy`) when any work or queue exists, PostGIS is under
pressure, or capacity would leave no foreground slot. At most one speculative
render can be active. A pan, zoom, source/style revision, visible load or
hidden tab aborts the browser lane. An already admitted native render may
finish under its existing lease; cancellation never falsely releases a
still-running native GPU/CPU job.

Speculation reuses the ordinary saved PNG cache key and its source deadlines;
it does not store a separate browser image or bypass revision/TTL checking.
The next actual visible request independently validates the normal cache entry.
Low zooms (<8), drafts, fresh/write-only, raster or unprovable PostGIS lineage
are not synthesized. Speculative rendering may reuse existing parent blocks
but does not launch additional parent probes, latent coverage fill or recursive
background prefetch. Failures are not retried. Health adds
`active_prefetch`, `prefetch_admitted`, and `prefetch_skipped`; logs classify
admission as `prefetch`.

Плитки упреждающе прогреваются вокруг установившейся области: до четырёх
соседних направлений и одна плитка соседнего масштаба. Направление движения
имеет приоритет, а вся очередь отменяется при новой навигации. Обычная карта
всегда имеет приоритет; отдельной копии
изображения в браузере нет. При изменении проекта действуют обычные правила
ревизий и срока жизни кеша. Это оптимизация ожидания, а не гарантия ускорения
каждой области: плотные или неполные данные могут быть пропущены.
