# Binary PostGIS render transport / Бинарная передача PostGIS

## EN
The renderer can read standard two-dimensional PostGIS geometry as binary WKB
(bytea), keeping all original typed non-geometry properties and exact source
selection. The bounded row response avoids creating a large aggregated GeoJSON
geometry document in PostgreSQL. Unsupported geometry, uncertain or near-limit
payloads retain the established GeoJSON read within the original request budget.
A speculative grouped read that already exceeds its measured binary wire
budget or row count bypasses the rejected union and uses complete independent
leaf reads, without retrying the same oversized union as GeoJSON.
No new database indices, derived tables, import or data changes are required.
Parent persistent vector blocks retain their complete established format and
revision rules. Inspector/query APIs retain their existing contract.

`MAP_POSTGIS_BINARY_GEOMETRY=1` (default) enables eligible render reads;
set `0` and recreate only the renderer to compare with the original path.
`MAP_LOG_LEVEL=debug` enables `postgis_transport` diagnostics with query
round-trip, decode times, payload byte counts and fallback outcome (not TCP
protocol overhead). These are independent from final PNG/source-cache hits.
The real regional CI compares the same Tula PBF/database and PNG bytes with
both settings, logs native SQL execution plans and timing samples. Results
depend on source geometry, attributes, cache state and hardware.

## RU
Рендерер может получать стандартную двумерную геометрию PostGIS в бинарном
формате WKB (bytea), сохраняя исходные типизированные атрибуты и условия
пространственного отбора. PostgreSQL не собирает большой GeoJSON с геометрией
для таких запросов. Неподдерживаемые геометрии и спорные ограничения размера
переходят на прежний путь GeoJSON в рамках бюджета запроса.
Если спекулятивная группа уже превысила фактический бинарный размер или
лимит количества, вместо повторного большого объединения выполняются
полные независимые запросы слоёв.
Индексы, производные таблицы, повторный импорт и изменение данных не требуются.
Полный формат постоянного родительского векторного кэша и его ревизии сохранены;
контракт диагностики объектов и запросов не меняется.

`MAP_POSTGIS_BINARY_GEOMETRY=1` (по умолчанию) включает подходящие запросы;
`0` возвращает прежний путь после пересоздания только рендерера.
`MAP_LOG_LEVEL=debug` включает события `postgis_transport`: время запроса с
передачей данных, декодирование, размер полезной нагрузки (без сетевого
служебного трафика), переход на GeoJSON. Это не показатели PNG-кэша.
Региональный CI сравнивает одинаковую базу реальной Тульской области, байты PNG,
SQL-планы и замеры двух режимов. Результаты зависят от геометрии, атрибутов,
кэша и оборудования.

## Design reference / Источник идеи
Independent Rust implementation inspired by the documented binary retrieval
mechanism in [MapServer mappostgis.cpp at 84320b9d](https://github.com/MapServer/MapServer/blob/84320b9d151fe8c9a2c29fa320f0225996e526c2/src/mappostgis.cpp#L1662-L1749).
No MapServer source code is copied.
