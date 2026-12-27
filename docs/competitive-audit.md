# Сравнительный аудит и программа развития Map Tile Render GPU

> Исторический аудит: ссылки на файлы и номера строк относятся к версии до реорганизации. Актуальная структура — [CODE_LAYOUT.md](CODE_LAYOUT.md).

Дата: 24.12.2026. Срез: main e759594dc7192127571f2c286303541913dafa36; проверенное дерево e60d1cd87a77fa05e4a1d276992542e6c2704cd2. Это анализ кода и публичной документации, а не утверждение что выполнены все пункты. CI этого среза зелёный по данным координатора: 116 Rust, 28 React и 7 Python проверок; количество тестов не равно количеству функций и не доказывает аппаратную производительность. Последующие коммиты по дорогам учитываются отдельным срезом. Отдельная практическая цель: PNG-карты и полноценная веб-студия, без обязательного внешнего рендера. MVT и печатная компоновка — отложенные пользователем направления.

## 1. Вывод и метод

Сильная база уже есть: Rust, единый контейнер, аппаратный/программный fallback, растровая выдача, локальные и PostGIS-источники, проектное хранение, настоящие геометрические символы, подписи и несколько способов генерализации. Не надо переписывать всё ради копирования конкурентов. Основной отрыв зрелых GIS — декларативные правила картографии по масштабу и данным, полнота растровой символизации, единая схема подготовки карты, безопасный каталог источников, метаданные/легенды, стандарты и операционная эксплуатация. Первая цель — не добавить тысячу переключателей, а обеспечить соответствие каждого переключателя фактическому серверному изображению во всех API.

Статусы: **Р** — присутствует в коде и описано проверками; **Ч** — часть возможностей; **Н** — в данном срезе не обнаружено; **О** — отложено. Р не означает соответствия стандарту целиком. По каждой новой функции обязательны схема, валидатор, UI, серверное применение, regression-тест и документация. Пользовательский визуальный результат проверяется на реальных данных previous regional fixture и синтетических контрольных геометриях. Сравнение охватывает основные классы систем, не буквально каждый существующий продукт.

## 2. Сравнительный обзор

| Система / первичная документация | Что брать как образец | Разница и стратегия |
|---|---|---|
| [MapServer LAYER](https://mapserver.github.io/es/mapfile/layer.html), [MAP](https://mapserver.github.io/sq/mapfile/map.html), [LABEL](https://mapserver.github.io/es/mapfile/label.html), [построение символов](https://mapserver.github.io/mapfile/symbology/construction.html) | Scale gates, классы, составные символы, группировка, данные и проекции, параметры маркировки, размер карты | Сначала реальная поддержка 1:N для источников/групп/слоёв/правил; затем символизация по атрибуту и составные рендер-проходы, легенда. Не исполнять произвольный mapfile. |
| [GeoServer overview](https://docs.geoserver.org/stable/en/user/introduction/overview/), [WMS reference](https://docs.geoserver.org/latest/en/user/services/wms/reference/), [SLD reference](https://docs.geoserver.org/stable/en/user/styling/sld/reference/), [REST styles](https://docs.geoserver.org/stable/en/user/rest/api/styles/) | WMS/WFS/WCS/WMTS, каталоги, стили, запрос объекта, легенда, права | Есть лишь ограниченный WMS/XYZ, собственный JSON. Добавить публикационные метаданные, безопасный Identify, легенду, WMTS, постепенный импорт подмножества SLD. |
| [GeoWebCache metatiles](https://geowebcache.osgeo.org/docs/current/concepts/metatiles.html), [seed/truncate](https://docs.geoserver.org/latest/en/user/geowebcache/rest/seed/) | Рендер блока с буфером, нарезка, предзаполнение/сброс кэша | Наш shared overlay частично решает швы. Не обещать метатайлы автоматически; добавить якорную сетку, ограниченный фоновой seed, квоту и отмену. |
| [QGIS Server setup](https://doc.qgis.org/testing/en/docs/server_manual/getting_started.html), [QGIS raster properties](https://docs.qgis.org/3.44/en/docs/user_manual/working_with_raster/raster_properties.html) | Проект и свойства слоёв определяют серверную карту, CRS, выражения, растровые каналы, NoData, пирамиды, стиль DEM | Проекты Р/Ч; выразительность, растровые настройки и инспекция источников Ч/Н. Не импортировать QGIS-проект как исполняемый код. |
| [Mapnik XML](https://github.com/mapnik/mapnik/wiki/XMLConfigReference), [TextSymbolizer](https://github.com/mapnik/mapnik/wiki/TextSymbolizer), [LineSymbolizer](https://github.com/mapnik/mapnik/wiki/LineSymbolizer) | Правила/фильтры/символизаторы, варианты размещения, повторение текста, caps/joins, буфер | Развивать проверяемые Rust-примитивы. Отдельная опциональная CPU-библиотека возможна только после численного сравнения с текущим fallback; лишний движок не обязательный. |
| [MapLibre style spec](https://maplibre.org/maplibre-style-spec/), [layers](https://maplibre.org/maplibre-style-spec/layers/), [expressions](https://maplibre.org/maplibre-style-spec/expressions/), [sources](https://maplibre.org/maplibre-style-spec/sources/) | Типизированные выражения, данные/стили, zoom-интерполяция, растровая раскраска, hillshade, шрифты/спрайты | У нас собственная схема растрового результата. Добавить безопасное подмножество выражений и конвертер, а не заявлять полную совместимость. |
| [TileServer GL configuration](https://tileserver-gl.readthedocs.io/en/latest/config.html) | Растровые и векторные тайлы, MBTiles/PMTiles, буфер, HiDPI, спрайты | В PNG рендере полезны настройки резкости, размеры 256/512 и буфер; транспорт архивов отдельный этап. |
| [Mapbox Studio](https://docs.mapbox.com/console-tools/studio/), [интерфейс](https://docs.mapbox.com/console-tools/studio/studio-interface/) | Рабочая карта, дерево, настройка стиля от общего к частному, инспектор данных, пользовательские файлы, предварительный показ/публикация | React Studio уже есть; сделать режимы «быстро / подробно», групповые изменения, palette tokens, инспектор объекта, журнал версий. Не копировать коммерческие ресурсы. |
| [MapTiler design](https://docs.maptiler.com/guides/map-design/editor/layers/styling/) | Подробное редактирование слоёв плюс глобальные быстрые изменения | Нужны редактируемые шаблоны, сравнение до/после и единицы в UI. |
| [ArcGIS map service](https://developers.arcgis.com/rest/services-reference/enterprise/map-service/), [легенда](https://developers.arcgis.com/rest/services-reference/enterprise/legend-map-service/), [hillshade](https://pro.arcgis.com/en/pro-app/3.3/help/analysis/raster-functions/hillshade-function.htm) | Список слоёв, экстент/CRS, cache vs dynamic, Identify/Query/Legend, растровые функции | Добавить функцию запроса объектов и легенду на основе того же renderer plan; растровые параметры и аналитические слои. Не нужна немедленная копия ArcGIS REST. |
| [GDAL gdaldem](https://gdal.org/en/stable/programs/gdaldem.html), [raster hillshade](https://gdal.org/en/stable/programs/gdal_raster_hillshade.html), [vector drivers](https://gdal.org/en/stable/drivers/vector/index.html), [raster drivers](https://gdal.org/en/stable/drivers/raster/index.html) | GDAL/OGR форматы, reprojection, DEM продукты, NoData и resampling | Уже используются GDAL подмножества. Основной приоритет — типизированный API над реальными опциями и ограничения ресурсов, версия GDAL определяет возможности. |
| [PostGIS docs](https://postgis.net/docs/), [Tegola](https://tegola.io/documentation/configuration/), [Martin](https://maplibre.org/martin/), [Martin tables](https://github.com/maplibre/martin/blob/main/docs/content/sources-pg-tables.md) | Интроспекция, индексные BBOX-запросы, управляемое SQL-представление, слой/карта и кэш, TileJSON, архивы | У нас настроенные PostGIS и безопасный preview. Расширить выбор источников и индексы, не разрешать DB auto-publication без явного согласия администратора. MVT отложен. |
| [OGC WMS](https://www.ogc.org/standards/wms/), [TMS](https://docs.ogc.org/is/17-083r4/17-083r4.html), [OGC API Tiles](https://ogcapi.ogc.org/tiles/), [SE](https://docs.ogc.org/is/05-077r4/05-077r4.pdf) | Формальные CRS/матрицы, совместимость запросов и scale semantics | Сначала проверяемый профиль WebMercator/PNG. WMTS и OGC API Tiles на общей матрице; Features/WFS и Coverages/WCS только при чётком read-only контракте. |
| [OpenLayers API](https://openlayers.org/en/latest/apidoc/), [Leaflet API](https://leafletjs.com/reference.html) | Клиентские взаимодействия, дерево, выбор области, hit detection, внешние слои | OpenLayers уже используется; не дублировать картографический движок. Клиентский стиль не должен подменять серверный PNG. |

## 3. Срез фактических возможностей

| № | Сфера | Статус и доказательство | Следующее изменение |
|---|---|---|---|
| 1 | Рендер | Р: src/gpu.rs, geometry.rs; CPU и wgpu; 4x MSAA, CPU triangulation, straight RGBA PNG; tests/render.rs | GPU profiling на реальном адаптере, отдельные метрики upload/draw/readback/encode. |
| 2 | GPU-DEM | Н: src/sources.rs вызывает GDAL CPU | Оптимизация CPU прежде compute; GPU паритет только по тестам. |
| 3 | Автовыбор backend | Р: README, compose.yml | Показывать реально выбранный backend, причину fallback. |
| 4 | PNG XYZ | Р: main.rs, tests/http_smoke.py | 512/HiDPI profile, PNG-8 только с измерением качества, JPEG/WebP для непрозрачного. |
| 5 | WMS 1.1.1/1.3.0 | Ч: src/wms.rs GetMap/GetCapabilities, EPSG3857 PNG; размер до 2048², ≤128 layer-tile операций | Scale context, корректные ошибки/метаданные, легенда и GetFeatureInfo. |
| 6 | WMTS/TMS | Н: маршруты main.rs | Read-only capabilities и tile matrix идентичная XYZ. |
| 7 | OGC API Tiles | Н | OpenAPI, tileset metadata/links, матрица. |
| 8 | WFS / Features | Н | Чтение ограниченных атрибутов/геометрий; никаких редактирующих транзакций. |
| 9 | WCS / Coverages | Н | Позднее, исходные значения DEM отдельно от рендер-карт. |
| 10 | CRS | Ч: локальный источник перепроецируется, выход EPSG3857 | EPSG4326 оси WMS1.3, ограниченный набор выходных CRS при корректном renderer. |
| 11 | ZIP | Р: src/export.rs, docs/xyz-export.md; до 4096 layer-tile | Оценка размера, отмена/прогресс/manifest, bounded streaming. |
| 12 | Большая WMS область | Ч: несколько тайлов, ограничение размеров и работ | Запрос масштаба отдельно от внутреннего z, далее metatiles. |
| 13 | Проекты | Р: src/project.rs, live_projects.rs; docs/PROJECT_STORAGE.md | Immutable revision, история, optimistic lock, rollback. |
| 14 | Конфиги | Р: schema Rust, JSON active/draft | Версия схемы и миграция старых проектов. |
| 15 | Группы и фильтры | Р/Ч: ProjectNode inherited typed filter | Прозрачность группы (явно индивидуальная либо групповой буфер), scale gate, булева логика. |
| 16 | Видимость | Р: inclusive min_zoom/max_zoom source/leaf | P0 знаменатель source/group/layer/rule. |
| 17 | Источник GeoJSON | Р: points, lines, polygon holes, collections; src/sources.rs | Статистика пропущенных объектов, стабильный ID. |
| 18 | OGR | Ч: GDAL локальные файлы, GPKG/SHP, CRS | Выбор внутреннего слоя и schema introspection; таблица проверенных форматов. |
| 19 | PostGIS | Р/Ч: настроенный индексный bbox, read-only, docs/postgis-catalog.md | Проверка SRID, план EXPLAIN без выполнения, пул соединений/таймаут, TLS перед удалённым размещением. |
| 20 | SQL | Ч: безопасный preview шаблона и типизированный фильтр; без произвольного выполнения | Только администратор заранее регистрирует SQL view, параметры binding. |
| 21 | Каталог | Р/Ч: src/catalog.rs, scope, выбор настроенных источников | Тип/столбцы/extent/CRS/лицензия/обновление/здоровье, пагинация и поиск. |
| 22 | OSM/PBF демо | Р: previous regional example, реальные 372 civil points 25 категорий в сводке проверок | Идемпотентный импорт в PostGIS на пустой БД, provenance/hash/time; PBF — OSM и не сам DEM, DEM отдельный GeoTIFF. |
| 23 | Удалённые COG/XYZ | Ч/Н: проверенный локальный raster, не свободный URL importer | Только allowlist endpoints, диапазоны чтения и cache quotas; никакого unrestricted SSRF. |
| 24 | Архив MBTiles/PMTiles | Н | Сначала read-only raster archive; затем deferred MVT. |
| 25 | Raster/imagery | Р/Ч: локальный GDAL warp | Канал/RGB/NIR, contrast/stretch/gamma, nodata, resampling, mosaic. |
| 26 | Живой hillshade | Ч: src/sources.rs:443–516 фиксированные multidirectional+compute_edges | P0 typed настройки ниже. |
| 27 | Terrain derive | Р/Ч: src/terrain.rs, TerrainPanel.tsx, docs/terrain.md; contours/spots/slope/aspect/shade/color/tri | DEM+параметры, просмотр, управляемое добавление результата в проект. |
| 28 | Вертикальный datum | Ч: метрический DEM, без преобразования datum | Метаданные/предупреждение неизвестного datum, не обещать точность. |
| 29 | Raster mosaic | Н | Упорядоченная коллекция, priority по NoData, overview. |
| 30 | Масштабная генерализация | Ч: src/generalization.rs, docs/GENERALIZATION.md, src/aggregation.rs | Общие типизированные операции, topology-preserving, детерминированность. |
| 31 | Агрегация зданий | Р/Ч: docs/BUILDING_AGGREGATION.md, nominal scale только для неё | Масштабный город/кварталы по классам, не склеивать улицы/воду, измеримая ошибка площади. |
| 32 | Топологические операции | Ч: локальное упрощение/агрегация, не полное покрытие | Dissolve/clip/snap/union на атрибутах + topology checks, отдельный derived source. |
| 33 | Дороги | Ч: geometry.rs, текущая отдельная работа join/casing/dash | Grade-aware непрерывные стыки, стабильная фаза, bridge/tunnel, тесты. |
| 34 | Линейные символы | Ч: style и геометрические штрихи | Несколько штрихов/обводок, паттерны повторяющихся гражданских символов, offset. |
| 35 | Polygon fill | Р/Ч: docs/PATTERN_SYMBOLS.md, PatternOptions | SVG/PNG patterns, world-origin alignment, цвет и прозрачность; JPEG при декодировании безопасно. |
| 36 | Point asset | Р: docs/POINT_IMAGE_SYMBOLS.md, PointAssetOptions | Anchor/angle/offset, измеряемые размеры, каталог и sanitizer. |
| 37 | Каталог гражданских знаков | Р/Ч: src/civil_symbols.rs; docs/CIVIL_SYMBOLS.md; 38 SVG/45 category mapping по сводке | Лицензированные исходные формы, OSM mapping и масштабы, визуальная легенда; не заявлять идентичность Генштабу. |
| 38 | Текст точки/линии/полигона | Р/Ч: src/labels.rs, docs/LABELS.md, tests/labels.rs | Многострочные, shaping/fallback, альтернативные позиции, максимальный угол/повтор. |
| 39 | Контуры и высоты | Ч: terrain derived + label config | Автоопределение поля elevation, главные/промежуточные изолинии, подписи вдоль линии, фильтр высот. |
| 40 | Collision | Р/Ч: shared_overlay.rs, declutter.rs; docs/SHARED_COMPOSITION.md, POINT_DECLUTTER.md | Spatial index, общий приоритет, метатайловый layout, тест 2×2/3×3. |
| 41 | Данные выражений | Ч: typed filter и отдельные варианты | Bounded AST for match/case/step/interpolate, null behavior; единый evaluator. |
| 42 | Style rule tree | Ч: single layer style и ограниченные subclasses | Составные paint/layout rules, fallback rules и stop/continue, диапазоны масштаба. |
| 43 | Размер знака | Ч: пиксели и отдельные настройки | Явный fixed px / scale-reference (аналог SYMBOLSCALEDENOM), min/max clamps. |
| 44 | Заливка SVG-редактором | Ч: pattern/assets, не полноценный canvas editor | Модальный безопасный редактор limited SVG primitives, preview + store asset. |
| 45 | Легенда | Ч: отдельные образцы/каталог символов | Генерировать из активных правил и масштаба тем же рендером. |
| 46 | Map inspector | Ч: MetadataPanel, canvas | Identify по клику, список слоёв, attrs + BBOX, отбор разрешённых полей. |
| 47 | UI | Р/Ч: React components/Tree/Editor/Terrain/Assistant | Virtualized tree, search, undo, quick edits, keyboard/focus, small screen layout. |
| 48 | Публикация стилей | Р/Ч: активировать draft, local template | Статус неопубликованных изменений, revision diff, publish/rollback. |
| 49 | Save/run | Р: единый compose.yml | Одна команда запуска, реальный health/backend, example compose отдельно. |
| 50 | Кэш | Р/Ч: tile_cache.rs, docs/performance-cache.md; bounded shared budget/TTL | Ключ revision+source+options+renderer+resolution, отдельный cache seed и disk quota. |
| 51 | Metatiles | Ч: shared world-coordinate layout, не общая metatile система | При необходимости после измерений deterministic grid, halo, crop. |
| 52 | Профиль скорости | Ч: docs/performance-release.md, холодная/тёплая CPU WMS previous regional fixture; не live DB/physical GPU | Реальный p50/p95/p99, stage timing, нагрузки 1/4/8/16. |
| 53 | Наблюдаемость | Ч: /healthz | Structured timings/error class/cache hit/queue/memory; metrics auth. |
| 54 | Auth | Н: request_guard.rs Host/Origin не authentication | Перед public deployment RBAC/project ACL, reverse proxy auth/TLS, rate limits. |
| 55 | Аудит | Ч: ограничения и ошибки | Actor/revision/action audit, redacted secrets, no raw SQL credentials. |
| 56 | AI | Р/Ч: src/ai.rs/ai_chat.rs, tests/ai_http_smoke.py | Строгие предложения, diff, отдельное подтверждение применения; проверка модели в UI. |
| 57 | PDF reference | Р/Ч: src/pdf_reference.rs, docs/pdf-vision.md | Локальный OCR опциональный, выбор региона/страницы, явный consent на provider. |
| 58 | MCP | Н | Изолированный read-only tool schema; не исполнять команды из данных/ответов. |
| 59 | Документация | Р/Ч: /docs + docs/*.md, smoke | Синхронизация схемы/API из build, tutorial и матрица поддержанных options. |
| 60 | Импорт SLD / style JSON | Ч: собственный native JSON, чужой формат не полная совместимость | Конвертер allowlist без XML внешних сущностей/URL, отчёт unsupported. |
| 61 | Печатные листы | О | Не делать сейчас; потом размер/DPI/легенда/масштабная линейка. |
| 62 | MVT | О | PNG приоритет; позже отдельный protocol and archive. |

## 4. P0 — масштаб 1:N, не приближение через целый zoom

### Семантика
В текущем LayerConfig (src/main.rs:48–82) лишь min_zoom/max_zoom и opacity, а ProjectNode Group (src/project.rs:143–170) не имеет собственных scale gates. src/aggregation.rs:60–67 вычисляет знаменатель для конкретной агрегации, frontend web/src/domain.ts — показ с reference latitude. Это не общая видимость. Требуется отдельный RenderScaleContext.

Важно: [реальный код MapServer msLayerIsVisible](https://github.com/MapServer/MapServer/blob/main/src/mapdraw.c) исключает равенство с нижним пределом и включает равенство с верхним: MIN < N <= MAX. [OGC SE §10.2](https://docs.ogc.org/is/05-077r4/05-077r4.pdf) определяет противоположную принадлежность граничной точки: MIN <= N < MAX. Нативный режим предлагается **MapServer-like**, так как пользователь просит аналог этих параметров. Явно документировать профиль; при будущем SLD импорте хранить профиль SE, не маскировать разницу округлением. Отсутствие границы — неограниченно, положительные конечные числа, min < max, invalid 400 и подсветка поля. Для старых JSON обе границы absent: прежнее изображение не меняется.

### Единицы и вычисление
OGC TMS использует номинальный пиксель 0.28 мм (~90.71 dpi). MapServer имеет отдельные RESOLUTION/DEFRESOLUTION по умолчанию 72 dpi ([MAP](https://mapserver.github.io/sq/mapfile/map.html)); поэтому native profile нельзя назвать бит-в-бит MapServer. Сохраняем единую WebMercator nominal grid для XYZ: N=40075016.68557849/(256·2^z·0.00028). В WMS вычисляем по запрошенному BBOX и dimensions, а не по выбранному внутреннему z. Для несквадратных пикселей определить явный профиль, предлагается geometric mean sqrt(resX·resY)/0.00028, документировать это как решение проекта, не как доказанное требование WMS. При расширении CRS использовать конвертацию единиц, тщательно проверить правила осей. Наземное расстояние в Mercator зависит от широты (приближённо cos(lat)); показываем отдельное приблизительное локальное значение, не используем разный cos(lat) на каждом тайле для переключения стиля — это создаёт швы. Агрегационный reference-latitude legacy не менять скрытно. HiDPI также не должен молча менять семантический масштаб: logical pixel size или явный профиль.

### Дизайн и распространение
- ScaleRange в source / group / layer / rule. Эффективный диапазон = пересечение предков с leaf; leaf не может ослабить ограничение источника. Старые z-гейты сохраняются и пересекаются; на первом этапе правило без общего AST может быть отдельным typed gate в style. Для группы выключение должно скрывать все leaf targets.
- В WMS единственный контекст на всю карту; internal tile z для sample density может снижаться по budget. Передавать resolved eligibility сквозь независимый и shared render, не повторно применять знаменатель от внутреннего z. Убрать опасность повторного gate в src/composite.rs, src/wms.rs, src/export.rs, src/main.rs. Для старых z-гейтов явно определить правило: внутренний sampling z не должен менять слой при одинаковом запрошенном масштабе; использовать nominal virtual z, округление совместимо с legacy или migration flag.
- Cache: request-specific scale/style rule mask может менять результат при одинаковых z/x/y. Ключ с effective eligibility + config revision (для continuous style также точные нормализованные параметры) или ограниченный uncached path. Не допускать попадания чужого проекта/масштаба.
- UI инспектор: «показывать на масштабах 1: ___ … 1: ___», кнопки взять текущий, чип причина скрытия («слишком мелкий масштаб», «запрет группы», «выключен»). Опциональный явный fixed px symbol; preview клиент↔сервер. Для WMS экспорт показывать целевой requested scale, для XYZ диапазон каждого z.
- Capabilities и metadata показывают заявленный диапазон и реальное ограничение. Не рекламировать SE/WMS strict conformance пока не пройдены отдельные профили.

**Acceptance**: N=MIN−ε, MIN, MIN+ε, MAX−ε, MAX, MAX+ε; одна/две границы, default, invalid NaN/infinity/negative, source+nested groups+leaf+rule, пустое пересечение; единая карта на обоих соседних тайлах; WMS image exact requested grid vs XYZ; WMS, который вынужден уменьшить source z, не переходит границу масштаба; shared/independent/ZIP совпадают по eligible layer; новый scale gate не вызывает запрос к DB для скрытого слоя; no cache cross-contamination; old fixtures unchanged. Публичный пример previous regional fixture z13/14/16/18 + 1:N подпись.

## 5. P0 — полный управляемый DEM/hillshade

### Что фактически работает
src/sources.rs:443–516 gdalwarp создаёт DEM в EPSG3857 с halo 1 пиксель и затем gdaldem hillshade с неизменными флагами multidirectional+compute_edges; gdal_translate обрезает halo, выдаёт PNG. Векторный style override для raster/hillshade отклоняется в main.rs. В отдельном terrain derive (src/terrain.rs:149–205, ~730) обычный hillshade с фиксированным -s 1 на зарегистрированной metric UTM сетке. UI TerrainPanel даёт выбор tool, interval/offset contours и параметры spots, результат скачивается; нет полноценного preview/регистрации в проект. Color relief получают по min/max с фиксированной палитрой, не по явной абсолютной легенде. DEM допускается только зарегистрированный локальный источник с проверками CRS/размера, метрическими высотами, без скрытого datum conversion. Существуют slope/aspect/tri/contours/spots. Live и derived shade сейчас намеренно разные defaults, не претендовать на равенство.

### Что требуется по сравнению с другими продуктами
| Свойство | GDAL / QGIS / ArcGIS / MapLibre | Сейчас | Следующее |
|---|---|---|---|
| Azimuth/Altitude | GDAL -az,-alt, QGIS и ArcGIS sliders | Фиксировано | typed degrees, normalize 360; проверка области. |
| Vertical exaggeration | GDAL -z, QGIS factor, ArcGIS z factor | Фиксировано | >0 конечное ограниченное поле. |
| Horizontal/vertical unit ratio | GDAL -s (новые версии также x/y scale), ArcGIS scale adaptation | Метрический UTM derive, EPSG3857 live, без UI | Explicit scale ratio и unit metadata; capability-aware backend. |
| Gradient method | GDAL Horn/ZevenbergenThorne | GDAL default | Enum, tests plane and roughness. |
| Direction modes | GDAL regular/multidirectional/combined/Igor; ArcGIS traditional/multi | live multi, derive regular | Enum, disabled incompatible az/alt; проверка installed GDAL. |
| Nodata / compute edges | GDAL compute_edges, QGIS nodata and transparency | Live hardcoded, derive fixed | Edge policy: preserve / interpolate where allowed, transparent NoData. |
| Color/opacity/blending | MapLibre configurable highlights/shadow/accent/exaggeration, QGIS ramp; ArcGIS blend | Overlay opacity only | Typed grayscale then optional colorize/multiply/source-over, explicit ramp. |
| Multi bands / histogram | QGIS raster properties | Подмножество fixed | Band selection/metadata, valid hist/sample. |
| Pyramids / resolution | QGIS, GDAL overview | GDAL warp, no UI | Select resampling/overview, max source resolution and budget. |
| Raster cache | GeoWebCache / tilesets | PNG tile cache | digest of options + DEM revision + resolution and algorithm. |
| Derived publish | Desktop GIS output layer | Download only | Preview generated asset, explicitly add to project via safe registered path. |
| Source CRS | GDAL reprojection | EPSG3857 live, metric UTM derive | Clear source units and CRS info; no claim exact physical slope in Mercator. |

Sources: [gdaldem](https://gdal.org/en/stable/programs/gdaldem.html), [QGIS raster properties](https://docs.qgis.org/3.44/en/docs/user_manual/working_with_raster/raster_properties.html), [QGIS terrain tools](https://docs.qgis.org/3.44/en/docs/user_manual/plugins/plugins_raster_terrain.html), [ArcGIS hillshade](https://pro.arcgis.com/en/pro-app/3.3/help/analysis/raster-functions/hillshade-function.htm), [MapLibre layers](https://maplibre.org/maplibre-style-spec/layers/). Не переносить параметры новых GDAL вслепую: автоматическое определение scale доступно только в новых версиях, Docker может иметь старую. Проверять runtime version/capabilities, регистрировать поддержанные mode combinations.

### Вертикальные срезы
1. Rust HillshadeOptions: mode, azimuth/altitude if applicable, z_factor, scale ratio, gradient algorithm, edge mode. Типизированная валидация, безопасный enum→argv, никакого произвольного CLI. Live defaults прежние multidirectional/edges; derive defaults прежние regular. Бэкэнд выбирает только реально поддержанные флаги, несовместимые поля отвергает с пояснением; не показывать unsupported controls. Проверить synthetic data flat/known slope.
2. Catalog and ProjectNode raster-specific options (не искусственно векторный Style); project inheritance, save/restore, controlled preview, same renderer code in XYZ/WMS/ZIP. UI collapsible «Рельеф / Освещение / Точность / NoData», numeric inputs + sliders, quick reset/compare, sample result from server. Metadata сообщает effective settings.
3. NoData mask, halo, stable source sampling. Distinguish height=0 and missing, valid dark0 and PNG transparency. Не применять tile-local relief scale correction: spatially inconsistent. EPSG3857 horizontal distortion document; optional physical profile later: common reference latitude/metric reproject + tests on known planes at multiple latitudes with seam parity. Для gradient важно физическое отношение вертикальных/горизонтальных единиц.
4. Color relief custom stops absolute/relative, typed interpolation/step, NoData alpha; preview histogram with capped sampling; легенда цвета на высотах. Distinct from illumination, combine only explicit blend/order. Slope/aspect units deg/percent and legend, TRI explanatory. Derived vector contours: index interval, major/minor, label field, smooth geometry topology unchanged; spot min/max by prominence and spacing with explicit nearest-known altitude.
5. Controlled publication: save result as asset under operator-approved project storage, hash metadata, source id, no arbitrary path writes, stable rerun and remove safely.

**Acceptance**: plane of known north/east slope reacts correctly to azimuth changes; flat surface altitude response, zfactor affects slope contrast; regular vs multidirectional distinguishable on known fixture; options invalid 400, unsupported disabled; derive/live when same grid/settings semantic parity; halo seam pixel check 2×2 adjacent tiles and WMS/ZIP crop; transparent NoData and real altitude zero; legacy image hash unchanged for old config; changed options invalidate only relevant cache; persist + activate/reload; memory/time budgets honored on high-resolution DEM; no synthetic map if GDAL error. Screenshots previous regional fixture hillshade only / color+shade / labels/roads overlay at three scales, with provenance of DEM and clear style controls.

## 6. Структурированная программа реализации после P0

Порядок не означает, что всё после пятой фазы никому не нужно. Каждая строка — самостоятельный вертикальный PR, который можно собрать и проверить до следующей.

### A — картографическая точность и внешний вид (P0/P1)
- A1 Дороги: однотипные connected segments со стабильной направленностью, caps/joins, casing and fill pass; не объединять разные z-order, bridges/tunnels, missing grade рассматривать явно. Acceptance: 4-сегментный перекрёсток, острый изгиб, dashed join, grade-separated crossing, граница тайла; CPU/GPU coverage compare. Скоординировать с текущим road worker; не переписывать конкурентно.
- A2 Иконки и условные знаки: гражданские категории (населённые пункты/транспортные узлы/лес/воды/культура/службы), редактируемый каталог SVG/PNG, реальные теги и подписи; добавить тест отсутствующего атрибута и незнакомой категории. Оригинальные и разрешённые активы, отдельное происхождение; не имитировать сертифицированный советский лист, не включать тактические/военные знаки.
- A3 Пять тематических шаблонов: обычный OSM-подобный (атрибуция данных не означает внешний рендер), гражданский советский-inspired, US-inspired, европейский civilian topographic, imagery+labels. Real previous regional fixture same extent at z13/14/16/18. Palette and categories explicit; доверие к исходному DEM отдельно. Внешние коммерческие палитры/иконки не копировать без разрешённых лицензий.
- A4 Symbols: fixed logical px across zoom (default when configured), reference 1:N scaling plus min/max, anchors, displacement, rotation from typed numeric attribute, test multiple zoom/DPR. Point and labels independent.
- A5 Text: fallback fonts with Cyrillic, Latin, diacritics; shaping library support, no font loading from arbitrary URL, maximum glyph/label lengths. Line text repeat spacing, maximum turning angle, upright, major contours; polylabel-like interior rather than centroid outside hole; point alternatives. Tests narrow polygons/holes/acute lines/Cyrillic and mixed scripts. Distinct label vs marker collision.
- A6 Priorities and generalization: stable sort importance with stable source/ID tie-break, priority by safe expression, collision radius/halo, group masks, alternative placement. Lower-priority suppressed only when actual overlap/spacing; identical adjacent-tile decisions using world anchor and bounded neighborhood. Shared composition already has ≤8 nonempty candidate layers; preserve bounded workload, surface clear status if exceeded.
- A7 Geometry derived pipeline: simplify preserving topology, dissolve by categorical attribute, aggregate connected civil building blocks with configurable distance/max area/footprint size, never bridge protected gaps/rivers/highways, clip/mask; compare metrics original vs derived. Avoid destructive DB writes.
- A8 Polygon and line patterns: modal SVG primitive editor (stroke/fill, scale, rotation, repeat, alignment), uploaded PNG/JPEG, image preview, equal origin across tile borders, asset security controls. Multiple outline passes can be derived from rule layer composition. Validate CSS no external refs/script, image limits and no malicious XML.
- A9 Style rules: local typed AST match/range/case/step/interpolate bounded depth/length, scale gate, null default, filter by string/number/bool allowed schema, layer paint order. Test one feature multiple rules and fallback. No JS eval/SQL or executable external format.
- A10 Legend actual render: class/color/symbol samples and elevation stops; same scale and visible layers, optional title/attribution, update on revision, GetLegendGraphic later. Exact swatch color test; hidden rule excluded and empty/no data clearly shown.

### B — sources and raster catalog (P1)
- B1 Catalog metadata inventory: allowlisted sources, geometry type, property names/types, source CRS, extent, row estimates (no full scan by default), revision/date/provenance/licence/health. Paginate, filter and show unavailable reasons. PostGIS introspection bounded statement timeout, no secrets exposed.
- B2 PostGIS parameter templates: safe filters whitelisted fields, parameter binding, operator-registered view SQL not user freeform, optional query template explanation without execution, bbox placeholders as typed values. Check index and real query plan with read-only role and connection pool; no enabling arbitrary SQL, no mutation.
- B3 OGR local files: register allowlisted path, choose GPKG layer, handle zipped shape safely, validate CRS and geometry type; fixtures known invalid/empty, failed feature count and explicit diagnostics. Format matrix by tested driver, not every GDAL driver claimed.
- B4 Example import: previous regional PBF and same-extent DEM GeoTIFF, provenance/hash/licenses and source time; idempotent on empty database, separate staging tables, transaction and index, no duplicate imports after restart; check actual DB-backed render and count. Single main Compose plus example configuration; data mounts read-only except dedicated store/cache.
- B5 Raster controls: band selector, grayscale/RGB, contrast min/max/stretch/gamma, transparency/Nodata, resample nearest/bilinear/cubic as supported, color map. Fixture per-band exact values, preserve alpha and no seams. Add imagery as source and overlay; no arbitrary URLs.
- B6 COG and mosaics: optional approved remote sources with strict host/protocol list, access via scoped credential server only, reject redirects to private/unapproved origins and malicious formats. Local COG range/overview first; mosaic explicit order, overlap blending only defined, noData handling. Benchmark bytes fetched and memory.
- B7 Archive raster MBTiles first, PMTiles optional: bounds, scheme row flip, format metadata; no unbounded reads. Add descriptor/TileJSON when useful.

### C — studio UX (P1)
- C1 Project dashboard: create/select, imported templates, home map extent, clear draft/active revision; project-specific endpoint copy examples. Active rendering unchanged until activation; dirty state and rollback; conflict detection.
- C2 Layer tree: source/group/leaf/rule hierarchy, searchable reorder with keyboard and virtualized large lists. Validate unique ids/no cycles/bounded depth; group filter, opacity semantics and scale chips.
- C3 Responsive inspector: point/line/polygon/raster/DEM tabs, context-specific controls, unit labels, help and actual backend support. Quick global palette/fonts plus advanced rule editor. Preview debounce and abort stale requests.
- C4 Map inspector: click object, exact source id, fields, geometry info, layer stack in stable z-order, selection only in preview. Visual bbox hit tolerance and limit; no leak of private attributes.
- C5 Visual quality workflow: split view before/after, locked camera/bbox/projection, screenshots actual app render, zoom presets, optional HiDPI. No external tile provider substituted unnoticed; attribution source vs renderer separately labelled.
- C6 Undo/redo, validation inline, error/empty/loading distinct; accessibility keyboard focus, contrast and mobile panels; no page overflow. Test Playwright width 390/1280, repeat edits with network delay, active snapshot unchanged on cancel.
- C7 GUI docs and repository docs: endpoint examples and source/style parameters generated or validated against schema, each unsupported property documented; reproducible diagrams, example styles and known limitations.

### D — service interoperability (P1/P2)
- D1 Protocol neutrality: central RenderRequest with bounds/CRS/scale/context/options/layers, normalized tile matrix metadata and explicit ordering. Preserve active project route URLs; global routes compatibility.
- D2 WMS hardening: XML capabilities and service exceptions, title/extent/schema, SRS/CRS handling for 1.1.1/1.3.0, transparent PNG/BGCOLOR, formats supported, scale declaration profile, content type; validate axis order standards tests. Keep current 2048 and work bounds unless approved and benchmarked.
- D3 WMS GetFeatureInfo bounded read-only pixel query and GetLegendGraphic derived from same style; supported MIME explicit, errors. Query hidden layer denied/empty as specified; attributes allowlisted.
- D4 WMTS 1.0 capabilities for native WebMercatorQuad, REST/KVP tile endpoint, tile matrix limits and styles; exact pixel compare XYZ. OGC API Tiles Core discoverability endpoints, same tile matrix identifier; use conformance test suite before claim.
- D5 Limited GeoJSON Features read-only paging, bbox/limit, stable cursors, filtering supported fields; no authorization bypass. WFS/WCS optional later after use cases. Do not equate rendered PNG with raw data.
- D6 Reprojection output: test EPSG4326 and one approved projected CRS with known coordinates, explicit unit/axis semantics and data definitions. Locked extent, clipping and antimeridian; never label one CRS and output another.
- D7 Import/export: own style JSON versioned, asset manifests checksums, portable project export no DB password; SLD/SE documented subset and MapLibre subset, report unsupported rules instead of silently lossy conversion, XML no XXE, no URL fetch. No arbitrary MapServer mapfile interpretation.
- D8 Output profiles: transparent PNG default, optional 512 physical pixels/2x with fixed logical scale, JPEG opaque only, WebP if supported; deterministic alpha and color space, response schema. Omit print until explicitly resumed. 

### E — performance and deployment (P1/P2)
- E1 Instrumentation: request ID, backend, source query/warp/geometry/label/buffer/upload/draw/readback/encode/cache times, count/bytes, queue time/error classes; redact DSN/path/attributes. Separate cold warm and hardware/software. Provide metrics and health for deployment; avoid sensitive labels.
- E2 Cache revision: project/style/source revision, tile matrix/format/options/renderer profile, scale gate and exact effective style; test cross-snapshot leak. Current bounded cache docs report root 256/64 MiB, project 128/16 MiB per active snapshot, shared project allocation 64 MiB including in-flight and evictions, TTL 30s. Preserve global bound. Source changed event or explicit revision; no cache poisoning via user strings.
- E3 Metatile/halo: independent vs shared vs block 2×2/3×3 compare label placement and geometry; fixed origin + deterministic crop and stable world collision. Measure budget for dense sources. Keep old paths if metatiling not faster. External seeding task separately limited.
- E4 GDAL cost: avoid repeated full warp if intermediates can be safely shared by identical source/options/extent; use overview, appropriate resampling, pooled worker limits; actual IO/CPU/latency metrics. GPU terrain computation only after correct CPU implementation.
- E5 Geometry cost: spatial indexes, precomputed zoom representations, batched triangulation, stable geometry style reuse; PostGIS fetch by bounded bbox using indexed source SRID; query cancellation and timeout. Benchmark real datasets stratified by feature/vertex count. No production guarantee on million polygons from synthetic data.
- E6 GPU improvement: batch buffers, staging reuse, reduce roundtrips and PNG bottleneck. Test native AMD/NVIDIA/Intel as hardware available; software Vulkan is not physical GPU. Compare edge coverage, colors, alpha, labels, no pipeline leaks. CPU mode always available; bounded memory.
- E7 Jobs: ZIP and cache seed asynchronous only if needed; bounded depth/concurrency, cancel, expiry, partial manifest, quotas and crash recovery. Request count limits remain.
- E8 Compose: one default root Compose auto GPU/CPU, optional device access as operator environment, non-root container, health/readiness, persistence mount, idempotent migrations. Test no device, software device, actual device when available. Do not use privileged container.
- E9 Bench gate: same binary profile, same source revision, same host, same request trace. Native CPU release real fixture documentation baseline WMS cold 2.416–3.103s, warm 0.119–0.121s (not live PostGIS); proposed no >15% warm latency or peak memory regression absent justified quality improvement. Record p50/p95/p99, 1/4/8 concurrent; 16 overload must bounded reject with 503/retry rather than OOM. Vertex and feature counts, requested output size, cache hit rate, stage time. Choose actual goals only after validated baseline. CI small tests, nightly benchmark, no fake GPU claims.

### F — operational security, AI and collaboration (P1/P2)
- F1 Threat model: local trusted installation not public multi-user. Host/Origin guard protects certain browser threats, not authentication. TLS reverse proxy, session/auth, CSRF, project-level roles read/render/edit/publish/admin; prevent access across projects including asset/exports/cache.
- F2 Sources: schemas aware allowlist, no free SQL or model generated shell, PostGIS read-only least privilege, prepared values, quota/error sanitized; optional TLS to DB before remote source use. Resource path traversal, symlink escapes, uploaded SVG/PDF/image test corpus. SSRF control before making external sources configurable.
- F3 Audit/restore: save immutable config revisions, optimistic revision conflict, atomic writes and migration, actor/action/timestamp/diff hashes; explicit rollback, no deletion without authorization. Backups and recovery test.
- F4 AI: server-scoped OpenAI-compatible provider selection/model ID/config, keys write-only via secret backend and never URL logs/JSON export, test connection with explicit operation; do not assume every vendor has same API capabilities. Only proposes typed style patch with validation, preview and explicit apply; no automatic DB/command/URL access. Malicious source/PDF content treated as data.
- F5 PDF vision: keep current local preview and explicit separate upload consent to model provider (only selected pages/fragments), optional bounded local OCR, citations to page and confidence, avoid copying protected resources. Assets original or licensed. Test text-only/vision unavailable/timeout; source PDF never appears in public repo. 
- F6 MCP: optional controlled read-only tools (list allowed fields, validate style, render preview), allowlist, argument and result validation, no arbitrary command; write proposal workflow separate and permission bound. Plugin disabled absent config. 
- F7 Shared project collaboration: only after RBAC for real multiuser. Concurrency conflict detection before live collaborative editing; compare active/draft and version history. 

## 7. Gates and next commits

1. **Scale 1:N** (P0) schema+context+routes+tests/UI. Merge only with deterministic boundary fixtures, backward compatibility, source/group/rule inheritance and WMS scale request. May split implementation into backend first then UI immediately; don't expose incomplete options.
2. **Hillshade typed live options** (P0) backend+UI+real pixel tests, then derive parity and color ramp as separate PR. Don't add disabled fake knobs.
3. **Road worker patch** independent; synchronize before merging concurrent renderer changes. PNG actual screenshots at known scales and crossing grades. 
4. **Civil cartography gallery** (P1) with visible legend/metadata, source/data attribution and configurable constant symbol sizes, then expression rules; validate user preference with images but continue tasks autonomously. 
5. **Catalog/introspection/DEM derived publication**; then protocol metadata and WMTS, then additional output formats and discovery.
6. **Performance and security gates** continuously; no publication of unprotected public admin surfaces. 
7. **Deferred** explicitly: print sheet/layout, PDF cartographic output, MVT vector delivery and editing; cannot be counted complete.

## 8. Regression and visual evidence matrix

Every slice tests build/lint, Rust unit + route integration, React component + live browser where feasible. Examples should include synthetic deterministic fixtures and a real real regional source snapshot. Run CPU and available software GPU, run physical GPU when accessible. Store version/hash, source date/licence, style and request in manifest with screenshots. For actual map quality compare same viewing area/scale, no external basemap overlay masking renderer. A tile seam test stitches neighboring images and checks geometry continuation, matching paint phase, collision consistency and no cut labels outside expected view cropping. Use tests/render.rs, tests/labels.rs, tests/civil_symbols.rs, tests/shared_composite_http_smoke.py, tests/terrain_smoke.py, tests/wms_parallel_smoke.py, tests/project_scope_http_smoke.py, tests/request_guard_http_smoke.py, tests/project_browser_live.py as starting fixtures, extend for new semantics. Verify on Linux Docker and user target OS when available; distinguish mocked UI from live data.

Measure label/marker overlap count, label displacement, line gap beyond epsilon, invalid topology, expected visibility by denominator, color stop/NoData correctness, WMS/XYZ alpha equality on exact grid, cancellation and peak memory. Automated checks supplement rather than replace cartographic visual review. Record measured evidence and known limitations alongside each merge. Use documented civilian cartography, source licences and original drawings; no unlicensed proprietary code or precise military symbology. No hidden copying of third-party hosted map images. 

## 9. Final recommendation

The project should aim for the usability of Mapbox/MapTiler Studio, the controlled scale and symbology of MapServer/QGIS, the interoperability and bounded caching of GeoServer/GeoWebCache, the typed model of MapLibre and safe sources of Martin/Tegola, while retaining one coherent Rust PNG pipeline. First make scale denominator and relief controls real, complete and testable, then deepen line/label/geometry appearance and publish the comparison gallery. Apply the report through measured, incremental commits to main after coordination, not speculative promises of complete feature parity.

