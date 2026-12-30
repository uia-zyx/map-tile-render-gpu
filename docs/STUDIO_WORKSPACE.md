# Рабочее пространство Studio / Studio workspace

Обязательная целевая навигация: **Настройки → Данные → Карта → Атлас** (Settings → Data → Map → Atlas). Правила универсальности и критерии приёмки описаны в [docs/UNIVERSALITY.md](UNIVERSALITY.md). Этот документ также сохраняет заметки о ранее реализованных элементах рабочих областей; они не являются подтверждением, что каждая целевая возможность уже реализована. Изменения интерфейса не должны менять геоданные, формат проекта или способ серверной отрисовки без отдельно проверенной миграции.

## Настройки / Settings

Единое место для настроек проекта, средств подключения, общих стилей, палитр, шаблонов, генерализации и параметров рендера. Определение подключения редактируется только здесь; в Данных выбирают это подключение для конкретного источника. Никаких независимых копий настроек.

## Карта / Map

- В верхней строке карты две кнопки скрывают/показывают панель слоёв и оформления, независимо. Ширину можно изменить перетаскиванием границы. На границе также работают стрелки (8 px, Shift — 32), Home/End и двойной щелчок для обычной ширины. Размеры и состояние панелей запоминаются в браузере; рабочая карта не переинициализируется. На узком экране остаются выдвижные панели, с Escape, фокусом и возвратом к открывающей кнопке.
- В дереве остаются контекстные действия, видимость и перетаскивание групп/слоёв. Образец показывает фактический базовый цвет/штрих или доступный локальный символ; динамический стиль обозначается значком правил, а не случайным цветом объекта. Ошибки источников видны по значку с подсказкой. Для выбранного слоя видно разрешённый диапазон z и текущий z; физические пределы масштаба остаются в свойствах слоя.
- В выбранном слое доступны простые параметры, отдельные расширенные разделы, диалог проходов и фильтр. Две кнопки отмены/повтора действуют только на несохранённый черновик оформления (до 32 состояний), без записи проекта. После применения и сохранения действуют обычные ревизии проекта; не смешиваем эти два механизма.
- «Объекты карты» использует существующий нативный инспектор: на desktop таблица/объекты занимают нижнюю панель под картой, не закрывая геометрию, на мобильном остаётся компактное всплывающее окно. Сохраняются текущие ограничения выборки, разрешённые атрибуты, пагинация и подсветка объекта. Никаких синтетических строк.
- Шестерёнка в строке карты должна вести к тем же настройкам проекта в рабочей области Настройки. Ранее реализованный переход на страницу Данные — историческая реализация, не отдельная настройка.

## Данные / Data

Источники сгруппированы по типам: слои сервера, подключения к базам и файлы проекта. Выбор показывает существующие метаданные таблицы/файла и число использующих его слоёв. **Добавить на карту** создаёт новый черновик слоя на основе выбранного источника (данные не копируются). Нажмите **Сохранить данные**; после успешной активации он виден на карте. Отмена сохраняет прежнюю конфигурацию. Обычный мастер нового слоя и группировка сохранены.

## Атлас / Atlas

Настройка листа, координатной системы, масштаба, оформления, предпросмотр и экспорт. Источники и параметры кэша выбираются из существующего состояния проекта; не дублировать администрирование источников, кэшей, WMS и подключений на поверхности экспорта. Поддерживаемые форматы и ограничения проверяются в действительном рендерере.

## Исторические границы этапа

Не добавлены выдуманные фоновые задачи или показатели. В этом этапе нет многооконных документных вкладок, отдельного менеджера заданий/журнала запросов, сравнения двух реальных рендеров и свободного PDF-компоновщика. Для этих возможностей нужны отдельные проверенные этапы; действующая визуализация, данные, экспорт, фильтры, история, проходы и диагностика сохраняются.

## Правила универсального интерфейса / Universal UI rules

Правила проекта закреплены в `AGENTS.md`. Названия общих инструментов описывают действие и тип геометрии, а не конкретную тему карты. Тематические названия остаются у выбранных шаблонов, источников и условных знаков. Ограничения конкретного алгоритма указываются коротко и точно. Длинные пояснения — в раскрываемой справке; обязательные предупреждения, лицензии и согласие на передачу данных остаются видимыми. RU/EN должны совпадать по смыслу. Данные, идентификаторы и API не переименовываются.

Project rules are in `AGENTS.md`. General tools describe actions and geometry, not a particular map theme. Thematic names remain with selected presets, sources and symbols. Actual algorithm restrictions are stated briefly and accurately. Detailed help belongs in disclosures; essential warnings, licensing and data-transfer consent stay visible. RU and EN must match in meaning. Data, identifiers and API contracts remain unchanged.

## Группы запросов / Query groups

Создайте группу с общим источником PostGIS из каталога. Общий запрос редактируется в свойствах группы; дочерние слои получают источник автоматически и сохраняют собственные фильтры и оформление. [Руководство и аудит возможностей / Guide and style gap audit](query-groups.md).

### Geometry style templates and symbol authoring

Use a layer's **… → Choose template** (or the same gallery in its inspector).
The original gallery stage introduced 63 appearance-only presets in nine categories (this is a historical count, not the current gallery size):
basics, transport, buildings/parcels, vegetation, water, boundaries, terrain,
points/features and thematic maps. Geometry and server capabilities determine
which presets appear. Search accepts Russian or English names; the gallery's
schematic swatches show actual preset paint values, not an external map or
an automatically inferred feature classification. Apply to the existing draft,
undo/redo if needed, then save the project through its normal revision-checked
workflow. Templates preserve independent feature filters and feature zoom
rules; built-ins also preserve labels and generalization. Shared styles require
the existing explicit shared-style editing or unlink action. No source binding,
layer ordering, or source data changes.

The existing SVG symbol/pattern editor adds 12 editable shape inserts and
horizontal/vertical mirroring. The canonical 64×64 artboard, drawing tools,
numeric geometry, grid/snap, vertex editing, bounded undo/redo and server
normalization remain. Flat icon import also accepts numeric viewBox dimensions,
rectangles, circles, ellipses, lines, polygon/polyline, and a single M/L/H/V/C/Q/Z
subpath (absolute or relative); cubic/quadratic curves are adaptively converted
to bounded editable vertices, not preserved as original Bézier control points.
Unsupported arcs, groups, multiple subpaths, CSS, external resources, scripts,
entities, and unsupported stroke details are rejected by the editable parser.
Static SVG upload remains subject to existing server validation. The editor
never inserts imported markup into the DOM. Only explicit server validation
and project save produce persistent renderer assets.


### One interactive MapLibre GL canvas

Studio uses the same MapLibre GL WebGL2 canvas, camera and controls for native XYZ PNG, mixed saved-layer preview and aggregated Tegola PBF + JSON. Native PNG is still produced by the Rust renderer, so masks, original WKB, exact curved labels and historical symbols retain their existing rendering path. Compatible PBF uses the validated server style; unsupported native styling remains explicitly unavailable in PBF rather than silently dropping a layer. No alternate vector producer or persistent browser cache is introduced. POST preview, operator partial receipts, bounded shared tile admission, aligned metatile cuts and prefetch are carried through the raster protocol. Projected extent selection, object inspection, drawing and relief preview retain the native API and EPSG:3857 semantics. OpenLayers is only retained as a coordinate/geometry utility for non-map workflows in this migration; no OpenLayers map is constructed by Studio.
