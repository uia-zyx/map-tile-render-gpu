# Detailed renderer logging

Default INFO/WARN request_complete reports validated XYZ, backend, HTTP outcome,
classified failure, effective PNG cache decision and bypass reason, selected
layer work, queue and source wait, geometry/rasterize/encode timings, actual
PostGIS query time, returned rows/bytes, rejection and raw/parent hits.

Set `MAP_LOG_LEVEL=debug` and `MAP_LOG_FORMAT=json` for individual layer
results, query mode, scene and cache levels, per-unit derived EPSG:3857 bounds
and requested padded WGS84 source search rectangles. No raw WMS bbox/URL,
SQL, DSN, filenames, headers, bodies or feature properties are emitted.
Multi-tile requests use -1 for ambiguous x/y; per-unit DEBUG has actual tiles.
Worker times overlap; row/byte counts are limited returned results, not full
table statistics. Existing RUST_LOG overrides MAP_LOG_LEVEL.

RU: по умолчанию INFO/WARN содержит краткий итог запроса, причину промаха или
обхода PNG, ожидание очереди, источники, PostGIS, геометрию, растр, PNG и ошибки.
Для подробностей по слоям и этапам установите MAP_LOG_LEVEL=debug,
MAP_LOG_FORMAT=json. Параметры SQL, DSN, исходные координаты WMS, атрибуты
и пути не выводятся. Время параллельных этапов может перекрываться.
