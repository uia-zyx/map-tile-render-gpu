# Нативные CPU-метатайлы

Метатайл — не склейка готовых изображений: сервер один раз выбирает
геометрию в общей области, растеризует её, решает коллизии подписей,
перепроецирует растры и рельеф, смешивает слои и формирует PNG.
Координаты, масштаб, размер символов и подписи остаются на нативной
сетке XYZ 256 px. Из общего изображения можно получить отдельный тайл,
не повторяя запросы источников и раскладку подписей.

## API

Доступны одинаковые корневые и проектные маршруты:

- `GET /metatiles/capabilities`
- `GET /metatiles/{z}/{x}/{y}.png`
- `GET /api/projects/{slug}/metatiles/capabilities`
- `GET /api/projects/{slug}/metatiles/{z}/{x}/{y}.png`

Параметры запроса:

- `layers` — упорядоченный список ID слоёв через запятую (до 32);
- `span` — 1, 2 или 4 нативных тайла с каждой стороны (по умолчанию 2);
- `x,y` — координаты верхнего левого тайла, кратные span; область
  должна помещаться в сетку указанного zoom;
- `renderer=cpu` — CPU без скрытой подмены GPU;
- `buffer` и `priorities` — как у общего composite-рендера;
- необязательные `crop_x,crop_y` — оба смещения от 0 до span−1:
  выдаётся ровно одна нативная ячейка 256×256.

Пример двух на два:

```text
/metatiles/15/19808/10490.png?span=2&layers=roads,names&renderer=cpu
/metatiles/15/19808/10490.png?span=2&layers=roads,names&renderer=cpu&crop_x=1&crop_y=0
```

Первый запрос — общий PNG 512×512; второй — его верхний правый тайл
256×256. Span=4 — 1024×1024, span=1 — нативный 256×256 с прежним
сохранённым composite-ключом. Это **не HiDPI** с прежним географическим
охватом одной ячейки: HiDPI и выбор разрешения обычного XYZ — отдельный
следующий этап. Обычные XYZ и WMS не меняются.

Полный PNG сохранённых стилей использует имеющийся ограниченный
проектный кэш с TTL 30 секунд и отдельным ключом span. Повторный crop
использует тот же сохранённый PNG (`X-Map-Cache: HIT`), если запись ещё
жива и не вытеснена. Смена активной ревизии проекта обновляет область
кэша. Это не долгосрочный дисковый кэш и не отключение обновления
источников.

## Ограничения первой версии

Один крупный CPU-метатайл одновременно на весь процесс, с прежними
бюджетами геометрии, источников, таймаута и временных файлов. Слот
сохраняется у продолжающейся блокирующей задачи, даже если клиент
прервал запрос. В ограниченном публичном просмотрщике метатайлы
отключены. Если стиль требует пространственную маску, растровый или
SVG-паттерн, графический/условный знак или активное объединение
зданий, expanded-запрос возвращает понятную ошибку, а не незаметно
склеивает дочерние тайлы. Эти буферы остаются следующей стадией.

## Проверка на реальной карте

GitHub Actions `Native metatile render and profile` (ручной запуск
или ветка `validation/metatile-*`): Rust 1.89 release, 4 CPU,
одна область Тулы, публичные OSM PBF и Copernicus DEM. Три группы
2×2 на z15 сравнивались с четырьмя отдельными холодными запросами XYZ
с двумя параллельными рабочими запросами (не заведомо медленный
последовательный эталон).

| Группа 2×2 | p50 | p95 (из 3 групп) |
|---|---:|---:|
| Четыре обычных XYZ, параллельно по два | 421,3 мс | 470,3 мс |
| Один настоящий метатайл 512×512 | 257,0 мс | 303,3 мс |
| Повторный общий PNG из кэша | 0,55 мс | 0,56 мс |

На этой области группа ускорилась примерно в 1,64 раза (−39%). Логи
подтвердили ровно четыре прохода против одного. Синтетический нативный
контроль с реальным GDAL, линиями, подписями на границе и растровым
источником совпал с отдельными XYZ/WMS побайтово по RGBA. На реальной
сложной карте две группы совпали полностью; одна отличалась только
одним пикселем из 262 144 (максимальная разница канала 14). Поэтому
мы не утверждаем абсолютное совпадение сложной геометрии между
отдельным и расширенным проходами: клиппинг на внутренних границах
может иметь минимальные различия округления. Каждый crop строго
совпал со своей областью расширенного PNG, а обычный XYZ с WMS —
полностью. Не измерялись все масштабы, все стили, физический CPU
пользователя или большие PostGIS-проекты.

© OpenStreetMap contributors (ODbL), Copernicus DEM.

## WMS parallelism

Set `MAP_WMS_TILE_WORKERS=auto` (default) or an integer 1–4 in the root/example environment before starting the renderer. Automatic mode uses available CPU parallelism, capped at 4 independent spatial tiles per ordinary WMS and 2 per large/projected WMS. An explicit number sets both to the same limit. Invalid settings prevent server startup. This controls tile concurrency, not the CPU raster worker count (`MAP_CPU_THREADS`). The existing shared render permits and WMS/export request limits still apply across all projects; layer order and output resolution are unchanged. Lower counts can be useful on memory-constrained hosts. The actual configured counts appear in `GET /wms/capabilities` as `tile_workers` and successful maps include `X-Map-Wms-Workers`; these are maximum in-flight tile jobs per request, not a guarantee of CPU utilization or throughput. WMS never silently switches to the metatile endpoint, and these options are not HiDPI.

## Studio preview

In **Data → Project settings → Renderer**, select CPU and a tile group size under the server PNG mode. Regular 256 px XYZ remains the default. The 2×2 and 4×4 selections request one native 512/1024 PNG for each aligned group and crop its 256 px cells in the browser, with one active group request and shared in-generation decoded images. Pending requests and cached images are released on source refresh, project/style change or mode switch; the completed group cache is bounded and expires after 30 seconds. The Studio explains incompatible visible styles, saved-state requirements and unsupported zooms; it does not switch silently to native individual tiles. This option affects preview only. Selecting an expanded metatile explicitly uses strict rendering: the ordinary Studio partial-source recovery remains enabled only for the regular 256 px mode. Existing WMS, XYZ and ZIP export contracts remain unchanged; metatile span is not HiDPI.
