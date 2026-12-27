# Кеш запросов PostGIS

Готовые PNG и ответы SQL кешируются **независимо**. Кеш запросов хранит проверенные
GeoJSON-буферы точных BBOX-выборок геометрии и атрибутов перед построением сцены.
Новый цвет, прозрачность или сохранение стиля не требуют повторного SQL,
если параметры выборки совпали и разрешено чтение запросов. При этом PNG предыдущей версии проекта не используется.
Маски, подписи и стили всё равно применяются при рендере.

## Настройка (.env сервера)

| Параметр | По умолчанию | Значение |
|---|---:|---|
| MAP_POSTGIS_QUERY_CACHE_MODE | read-write | off / write / read-write |
| MAP_POSTGIS_QUERY_CACHE_TTL_SECS | 10 | 0–30 секунд от завершения успешного SQL |
| MAP_POSTGIS_QUERY_CACHE_GLOBAL_MIB | 32 | 1–512 MiB на все области |
| MAP_POSTGIS_QUERY_CACHE_SCOPE_MIB | 8 | 1–128 MiB на область проекта |
| MAP_POSTGIS_QUERY_CACHE_SOURCE_MIB | 8 | 1–128 MiB на источник в области проекта |
| MAP_POSTGIS_QUERY_CACHE_EPOCH | пусто | операторская метка поколения, до 128 байт |
| MAP_POSTGIS_QUERY_CACHE_DISK_MISS_REUSE | 0 | 1 разрешает чтение SQL-кеша при промахе дискового PNG (только read-write) |

Лимиты: источник ≤ проект ≤ глобальный. Не более 128 записей в области.
Нуль TTL принудительно выключает кеш. Режим **write** выполняет SQL каждый раз,
когда рендер действительно обращается к источнику, и сохраняет успешные ответы,
но не читает их и не объединяет запросы. **Off** не читает и не сохраняет.
**Read-write** объединяет идентичные одновременные промахи. Перезапустите renderer
после изменения .env; Redis и новые индексы не нужны. Кеш оперативной памяти
не сохраняется при перезапуске.

## Идентичность и безопасность

Ключ содержит SHA-256 точного DSN (включая роль, БД и параметры подключения),
идентификатора источника проекта/настроенного подключения, таблицы и геоколонки,
эффективного наследуемого фильтра. Отдельно учитываются точный BBOX с отступом,
фактическая SQL-видимость на выбранном масштабе, упрощение геометрии,
фильтр маски и версия контракта атрибутов (сейчас SQL запрашивает все негеометрические
поля; отдельная SQL-проекция подмножества ещё не реализована). Сырые DSN,
значения фильтров и хеши идентичности не выводятся в API и логи.

В рамках резидентного проекта кеш переиспользуется между сохранёнными версиями
стиля; другой проект, другой источник, другой фильтр, BBOX или SQL-параметры
не разделяют результаты. При удалении проекта из LRU область освобождается
после завершения старых запросов. Ограничения учитывают выделенную память
результатов всех областей, в том числе старых снимков с активными запросами.
Под лимитом источника вытесняются только его старые записи; общий лимит может
вытеснять старые записи этой области, но не чужих проектов.

Неполные, невалидные, отменённые и неуспешные запросы не сохраняются. Метаданные,
табличная инспекция, SQL preview и AI запрашивают данные отдельно; точечный
геометрический инспектор использует ту же ограниченную выборку, что и рендер.

## Свежесть и очистка

TTL ограничивает возраст **ответа**, а не определяет версию живой базы. При
внешнем изменении данных используйте короткий TTL, режим write/off или целевую
очистку источника. `MAP_POSTGIS_QUERY_CACHE_EPOCH` — явная метка оператора,
не автоматическое обнаружение изменения БД; при смене поколения данных
перезапустите renderer с обновлённой меткой: она также меняет область дисковых PNG для проекта с PostGIS. Региональные смены физической
таблицы/схемы и DSN меняют идентичность источника.

**Данные → Настройки проекта → Рендер → Кеш запросов PostGIS** показывает режим,
число запросов/попаданий, TTL и объём памяти. Выберите слой PostGIS, очистите кеш
его источника. `POST /api/projects/{id}/query-cache/clear/{layer}` удаляет все
запросы этого источника в текущем проекте; другой проект и другой источник
не затрагиваются. Запущенные до очистки запросы не запишут старый ответ.
Готовые RAM/дисковые PNG намеренно не удаляются: их TTL и сброс независимы.
Для немедленного нового кадра в режиме единого PNG используйте явный повтор
с `recover_sources:true,fresh:true` (обычный preview, не строгий экспорт).
Режим write/off влияет только на SQL-кеш, а не на уже готовые PNG.

По умолчанию (`MAP_POSTGIS_QUERY_CACHE_DISK_MISS_REUSE=0`) промах дискового PNG
всегда читает источники заново. При `=1` и обоих режимах read-write промах
может использовать **уже проверенный ответ SQL**, при этом растры читаются
заново. Изменение цвета даёт новый PNG без повторного SQL. Срок PNG считается
от самого старого фактически использованного ответа; если этот возраст уже
достиг TTL дискового кеша, PNG возвращается клиенту, но не сохраняется.
Дата сохраняется атомарно на управляемом временном файле, учитывается после
перезапуска. Невозможность сохранить возраст означает отказ от записи кеша.
Режим disk write и явный fresh всегда обходят оба чтения кешей. Обновление
фильтра, маски, SQL-зависимой видимости, области или поколения не переиспользует
неподходящие результаты. Очистка SQL-кеша и очистка готовых PNG независимы.

В `/healthz` и `/api/projects/{id}/healthz` выводятся только
`postgis_query_cache` (режим, TTL, лимиты, число записей, занятая память,
попадания, начатые запросы, успешные запросы, ошибки, число очисток).
Не выводятся SQL, DSN, таблицы, атрибуты или параметры.

## Проверка

CI использует реальный PostGIS с read-only ролью и `pg_stat_statements`:
несколько слоёв с идентичным запросом, отдельные проекты, сохранение стиля
без SQL, смена фильтра/проектного источника, свежий повтор, очистка одного
источника, ошибки и режимы off/write; сравниваются точные PNG. Дополнительно проверяется реальный PostGIS с дисковым PNG, видимая смена цвета без SQL, истечение исходного возраста, перезапуск, fresh и write-only. Нагрузочный
эффект измеряется на конкретных данных и оборудовании, без обещаний универсального
ускорения.

### Кеш подготовленной геометрии (RAM)

`MAP_POSTGIS_SCENE_CACHE_MIB=8` (0 — отключить, 0–64 MiB, не
больше квоты проекта) хранит неизменяемые сцены: проецированные координаты,
треугольники полигонов и пространственный R-tree. Не хранит PNG, стили или
маски; новый цвет, толщина, подписи и другая визуализация пересчитываются.
Сцена повторно используется только после успешного исходного чтения того же
неизменяемого кешированного содержимого. При точном SQL-кеше повторный
разбор GeoJSON не нужен; при родительском кеше выборка и проверка геометрии
дочернего bbox остаются обязательными, повторно не строится сцена для
идентичных bbox и эффективного правила видимости. Новое поколение данных,
истёкший TTL, изменение источника/фильтра/границ выборки, замена исходного блока, явный `fresh`,
режимы `off`/`write`, публичный просмотр и гибридные рисуемые слои исключают
неподходящее повторное использование. Смена только оформления может переиспользовать точную сцену; данные не переносятся между проектами.
Сцены имеют 64 записи LRU на снимок, консервативную оценку выделений памяти
и используют существующий глобальный лимит PostGIS RAM (`...GLOBAL_MIB`).
Состояние и счётчики — `healthz.postgis_query_cache.scenes`; подробный этап
`scene_decode` сообщает `hit`, `miss`, `bypass` или `error`.

### Interactive source concurrency

`MAP_RENDER_SOURCE_FANOUT=auto` keeps two parallel source preparations (the safe default).
An explicit `3` or `4` can widen ordinary PostGIS previews at z12 and above,
while retaining configured paint order. The native eight-source fixture measured
120.08 ms median with two tasks and 364.86 ms with four: more parallel work is
not a general speed improvement; use opt-in only after measuring your own workload. The limit is capped by the maximum admitted HTTP tile count so the
existing eight source-work slots cannot be multiplied. Wide/overview, WMS,
metatile, raster, masks, drawing-overlay and public-viewer paths retain their
previous two-source window. Set it to `2`, `3` or `4` to cap selective
preview fanout; a larger value is not a request to increase database connections.

Equivalent native group unions share an active generation-fenced result across
concurrent requests (including cache-off in-flight work). Each caller still
partitions and applies independent typed filters; the weak registry does not
retain a completed result beyond the caller lifetime or readable raw-cache TTL.
Speculative union SQL has a 2.5-second statement deadline, independently of
ordinary exact layer reads (10 seconds). Group timeout and group size rejection
skip only the speculative union on comparable requests; exact layer reads,
visibility, order, freshness and partial-source diagnostics remain unchanged.
The debug event `composite_source_fanout` and health counters
`batch_coalesced` and `batch_speculative_cooldown_skips` expose this behavior.

### Resource-aware scheduler (opt-in)

The shipped default is still `MAP_RENDER_MAX_ACTIVE=2` and
`MAP_RENDER_SOURCE_FANOUT=auto` (two). Explicit active counts 1–4 retain
previous semantics. To test adaptive concurrency, set `MAP_RENDER_MAX_ACTIVE=auto`.
It starts at up to two, detects actual CPU affinity/quota and visible memory
cgroup limits, and caps at three with ≥8 CPUs/8 GiB or four with ≥16 CPUs/16 GiB.
Missing cgroup memory evidence conservatively caps at two. It only raises
capacity after a sustained healthy interactive queue and low measured database
pool wait/occupancy; memory pressure, pool saturation, or worse completion
rate lowers the limit without cancelling admitted work. Separate idle bursts
start conservatively. One bulk job remains allowed and bulk WMS worker
capacity is not widened. The process-wide source/DB work cap stays eight;
this is not an increase to PostgreSQL max_connections.

`MAP_POSTGIS_POOL_IDLE_PER_DSN=2` remains the default. Set it to `auto` to
retain up to the exact DSN's observed concurrent peak (2–4), or an explicit
1–4. This never changes the eight active and eight idle global ceilings,
credential isolation, read-only transaction reset, connection lifetime or
cancellation. `/healthz` exposes aggregate `postgis_pool` active/waiting,
wait EWMA, connect/reuse and idle counts, plus `render_admission` effective
resource bounds, current limit and adaptive increases/decreases. No DSN
or SQL values are exposed. Enable auto only after measuring the same workload
on the actual target container; the default remains fixed two until broader
high-core native benchmarks show a benefit.


## Durable regional vector storage (disk primary)

For an imported, launcher-validated immutable regional generation the example
uses `MAP_POSTGIS_EXACT_DISK=1`, `MAP_POSTGIS_EXACT_DISK_MAX_MIB=unlimited`
and `MAP_POSTGIS_EXACT_DISK_TTL_SECS=unlimited`: the exact BBOX/attribute
result remains valid until source generation/epoch/filter/query contract or
explicit source refresh changes. Turning speculative parent caching off does
not disable exact disk. Mutable/external PostGIS sources keep the short RAM TTL
and do not receive indefinite exact storage. A numeric exact TTL remains
available.

Unlimited disk mode does not evict by a fixed file count or enumerate all
results on startup. It uses private source-hash/key-sharded paths, checksums,
revision tombstones, atomic writes and the physical free-space reserve
(`MAP_POSTGIS_EXACT_DISK_RESERVE_MIB`, default 5120, minimum 256 MiB).
Existing flat-format exact files remain readable when their identity matches.
Health reports `index_mode=direct_sharded`, a bounded verified metadata count,
session writes/bytes and available bytes; total entries/bytes are intentionally
null rather than requiring an unbounded directory scan. Explicit finite disk
quota retains the previous bounded flat LRU format.

Regional parent disk also defaults to unlimited physical reserve; managed
parent keys have a distinct immutable suffix, mutable parent data retain
the configured parent TTL. Existing raw GEOS/exact coverage proofs remain.
Read workers (4) and exact write workers (2) wait on separate bounded
semaphores rather than silently dropping a busy disk operation. Distinct
writes stage in parallel; per-key source singleflight spans SQL through the
durable commit, while atomic revision fencing prevents stale writes.

Example RAM cache quotas now default to `auto`: at most 1/32 of effective
container memory (8–1024 MiB global, source/project quotas bounded within),
with short-lived hot promotion of previously verified disk results. Original
SQL time is preserved; finite source expiry cannot be renewed by RAM promotion.
Explicit numeric settings remain accepted. Large uncached/partial source reads
retain existing safety bounds; this is not unlimited per-query memory.
