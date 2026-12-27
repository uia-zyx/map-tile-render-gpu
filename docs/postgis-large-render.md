# Complete bounded ordinary PostGIS streams / Полный ограниченный поток PostGIS

`MAP_POSTGIS_LARGE_RENDER=1` (default when WKB is enabled) lets an ordinary
catalog-backed renderer on coarse tiles (z0–12), and on detailed tiles only for independently painted simple native EPSG:3857 polygons, read a complete native binary result beyond legacy
20,000 features / 32MiB logical GeoJSON. It is not a new cap for speculative
parent/group blocks or inspector/file/AI operations. The source is selected
exactly once inside a read-only transaction with a count-first preflight that skips binary encoding for over-count sources, and fully decoded before the normal
canonical feature order, geometry, masks, styles and label collision engine
are applied. No partial source pages are painted. Large noncacheable sources
never serialize a giant GeoJSON cache entry or retain a prepared scene. Detailed polygon eligibility excludes active labels, masks, aggregation/topology or polygon simplification, complex paint, and hybrid overlays; actual polygon type and SRID are verified inside the read-only metadata transaction. All other detailed sources use the established WKB path. An over-budget speculative group falls back to its ordinary children under the same policy. Hybrid local drawing overlays keep
the established limits until their peak copy budget can be bounded.

Hard source admission: at most 100,000 rows, 64MiB compact wire payload,
4,000,000 vertices, 100,000 components, 512MiB conservative memory reservation
per source and 1GiB shared reservation across ordinary streams. A reservation
includes row framing, decoded objects, feature ordering and native scene
construction; it is retained through the Scene lifetime. These are explicit
estimated memory admission limits, not a measured operating-system RSS limit.
The existing independent renderer/mesh/label budgets still apply. An unsupported
geometry falls back to the established exact query; exceeding a hard limit
returns an explicit source budget failure, never silently truncates data.

RU: при включённом WKB параметр `MAP_POSTGIS_LARGE_RENDER=1` (по умолчанию)
разрешает полный поток обычного слоя из PostGIS на z0–12, а на детальных тайлах — только независимую простую отрисовку полигонов EPSG:3857 сверх прежних 20 тыс. объектов
и 32 МиБ JSON. Родительские и групповые спекулятивные запросы сохраняют свои
ограничения. Полный выбор делается в одной read-only транзакции; порядок,
генерализация, маски, подписи и стили применяются после чтения всего набора.
Части результата отдельно не рисуются. Крупный набор не сохраняется в огромном
GeoJSON-кэше или кэше сцен. На детальных тайлах активные подписи, маски, агрегация, упрощение полигонов, сложное оформление и гибридные слои сохраняют прежний порог. Тип геометрии и SRID проверяются в той же read-only транзакции; отказ группового запроса переходит к отдельным слоям по тем же правилам. Гибридные слои с локальными дополнениями пока используют прежний
порог из-за дополнительной копии геометрии. Ограничения: 100 тыс. объектов,
64 МиБ компактной передачи, 4 млн вершин, 100 тыс. компонент, оценочно
зарезервировано до 512 МиБ на источник и 1 ГиБ суммарно. Это бюджет допуска
по консервативной оценке, не фактический RSS процесса. При превышении источник
возвращает явную ошибку, а не обрезается случайно. `0` возвращает прежний порог
после пересоздания только рендерера.
