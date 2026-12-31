# Osmium: тематические физические таблицы PostGIS (опция)

Это реальный **Osmium Tool 1.18.0 / libosmium 2.22.0**, не Imposm
и не переименование osm2pgsql. Профиль входит в региональный example.
Основной osm2pgsql Flex не заменяется автоматически.

## Запуск

В examples/.env.local (игнорируется Git) задайте:

    OSM_PBF=C:/GIS/my-region.osm.pbf
    OSM_IMPORT_PROFILE=osmium
    OSM_OSMIUM_ERROR_POLICY=report
    IMPORT_MODE=replace
    # DEM по-прежнему настраивается обычными DEM_* параметрами.

Первый запуск из корня:

    python tools/start_renderer.py --example --setup --open

Если поколение уже существует, **явно** запустите импорт и сервер
(launcher останавливает прежний renderer при необходимости):

    python tools/start_renderer.py --example --import-only
    python tools/start_renderer.py --example --open

Эквивалентный обычный импорт из папки examples, если .env.local
существует:

    docker compose --env-file .env --env-file .env.local --project-directory . -f import/compose.yml run --rm --build importer

Не используйте down -v: при смене профиля новый снимок создаётся
в отдельном поколении, старые данные и проекты сохраняются. После
импорта можно вернуть IMPORT_MODE=auto; совпадающий PBF/настройки
проверяются и **не импортируются повторно**. Для возврата к Flex
явно установите OSM_IMPORT_PROFILE=flex и IMPORT_MODE=replace.
Идентификаторы слоёв, конфигурация проекта, MAP_REGION_DSN и
поддержка исходного рельефа остаются прежними.

Прямой SQL-режим сохранённого проекта позволяет рендерить без
готового кэша Tegola. В обычном кешируемом проекте требуется
подготовить совместимое поколение Tegola, как и для Flex; сам импорт
не объявляет кэш автоматически готовым.

## Что создаётся

Osmium читает PBF и выдаёт родные PG COPY записи с WGS84 EWKB,
уникальным идентификатором геометрии и полным JSONB тегов. COPY
передаётся через pipe в временную таблицу PostGIS: большой текстовый
файл выгрузки не создаётся. Классификация сохраняет реальные
идентификаторы n/w/r и исходные OSM теги, переводит в EPSG:3857
для существующего рендера. Временные метаданные содержат только ID,
классификацию и причину отказа, не вторую копию геометрий. Исходный
PBF с SHA256 хранится в управляемом поколении.

Для кварталов добавляются прежние map:quarter_class и map:quarter_basis;
если исходный тег уже использует такое имя, оригинальное значение
остаётся в original_derived_tags. Сравнение исходных тегов
восстанавливает оригинальные данные без потери значений.

Три совместимых родительских таблицы planet_osm_point,
planet_osm_line, planet_osm_polygon разбиваются LIST partitioning
по виду и категории. **Данные находятся непосредственно в физических
дочерних таблицах**, а не копируются в каждую карту или слой.
Catch-all раздел оставляет прочие объекты доступными.

| Слои примера | Физическая таблица |
|---|---|
| landuse, overview-landuse | osm_landuse |
| rural-settlement | osm_settlements |
| green и overview | osm_green_other |
| forest и overview | osm_forests |
| water и overview | osm_water |
| buildings | osm_buildings |
| части зданий | osm_building_parts |
| natural-areas и overview | osm_natural |
| major-roads и overview | osm_roads_major |
| secondary-roads и overview | osm_roads_secondary |
| minor-roads | osm_roads_local |
| paths | osm_paths |
| railways и overview | osm_railways |
| streams и overview | osm_waterways |
| barriers | osm_barriers |
| admin-boundaries и overview | osm_boundaries |
| coastline и overview | osm_coastlines |
| places и overview | osm_places |
| trees | osm_trees |
| прочие/смешанные POI, misc-lines, other-areas | соответствующий родитель + фильтры |

Overview использует те же таблицы и overview=yes, не дублирует геометрию.
Совместимый запрос по родительскому имени содержит kind/category
и физически исключает неподходящие разделы. В manifest.json есть
карта всех 37 слоёв и унаследованных фильтров (osmium.style_routes).
physical_leaf — подсказка для стандартного набора фильтров, а не
ограничение пользовательских запросов; смешанные фильтры остаются
на совместимом родителе.

Новые разделы получают GiST по геометрии, B-tree по kind/category
и overview, затем CLUSTER и ANALYZE. Существующие другие поколения,
индексы и пользовательские таблицы не изменяются. До публикации
проверяются точные имена и типы всех ожидаемых таблиц/индексов,
отсутствие посторонних функций и точные связи parent/child. Роль
region_reader получает только SELECT на совместимых родителях/разделах,
read-only по умолчанию. Таблица карантина не выдается renderer-ролям.
Очистка не удаляет внешние зависимости, а при смене профиля прежнее
поколение сохраняется.

## Ошибки, неполные данные и ограничения

По умолчанию OSM_OSMIUM_ERROR_POLICY=report сообщает число ошибок
Osmium, исходных/представленных/непредставленных relations и
карантинных геометрий. Некорректная или непроецируемая геометрия
сохраняется в osm_invalid_geometry с причиной, оригинальными
EWKB/тегами; не попадает в стандартный рендер. Ошибки не заменяются
фиктивными объектами. Дублированная интерпретация замкнутого way
как линии и площади выбирается по правилам совместимого стиля;
граница может намеренно существовать в двух разных семействах.

OSM_OSMIUM_ERROR_POLICY=fail включает строгую политику: ошибка сборки
останавливает staging, предыдущий active сохраняется. Osmium export
не материализует все типы relations: маршруты, сложные relation
topology и неполные relations остаются в оригинальном PBF. Число
непредставленных отношений явно записано в manifest; они не
интерпретируются как удаление исходных объектов. Строгий режим может
обнаружить неполные relations даже когда обычный отчёт Osmium
сообщает ноль ошибок. Это не полная замена произвольного OSM parser.

Node location index выбирается как sparse mmap, если оценка
32 байта × число nodes укладывается в OSM_CACHE_MB. Иначе используется
sparse file index в staging, с существующим лимитом
OSM_MAX_FLAT_NODES_GIB и проверкой свободного места.
OSM_NODE_STORE=flat принудительно выбирает sparse file; postgres для
Osmium не поддерживается (это middle store osm2pgsql). Это проверка
только node index, не абсолютный предел RAM (libosmium собирает
relations). Общий job timeout и COPY statement timeout остаются.
Планетная загрузка, пиковая RAM и TB throughput не измерялись.

## Измеренные результаты (реальный Monaco)

Проверен настоящий Geofabrik OSM PBF, 710,270 B, SHA256
9f15a769c9d95ca453044715339aa6b60498ac6715c2df13e8f0036840b47249,
PostGIS 3.5.2 / PG17.12. Стандартный managed importer, локальная
изолированная БД. Osmium экспортировал 12,819 геометрий:
4,301 точка, 4,021 линия, 2,274 полигона в рендере = 10,596;
2,223 альтернативных представления подавлены; карантин0.
Из 354 исходных relations 62 представлены площадями, 292 не
отрисованы. Отдельный строгий запуск фактически отказался
с диагностикой **36 incomplete relations**, старый active сохранён.
Все 10,596 выбранных IDs, EWKB после той же PostGIS трансформации и
восстановленные исходные JSONB теги точно совпали с независимым
Osmium COPY выводом.

Тот же Flex: 4,301/4,142/2,275. Все общие 10,596 IDs имеют те же
прежние поля name/kind/category/overview/priority и значения всех
прежних тегов. Byte-EWKB между парсерами не идентичны; для каждого
общего ID дискретное расстояние Hausdorff <=1 см, максимальное
0.0000832 м (~0.083 мм) на этой реальной выборке. 121 дополнительная
линия Flex и 1 дополнительный полигон — только relation IDs, не
потерянные исходные node/way IDs. Это не доказательство одинаковой
геометрической семантики других регионов.

| Реальный layout | Размер таблиц + индексов | Геометрические строки |
|---|---:|---:|
| Flex, 3 таблицы | 4,612,096 B | 10,718 |
| Osmium: 6 родительских/промежуточных + 30 физических (включая карантин) | 5,865,472 B | 10,596 |

Osmium thematic stages 12.117 s и повторный компактный запуск
5.896 s под меняющейся нагрузкой. Flex в данном совместном запуске
14.453 s, ранее отдельный Monaco Flex 6.57 s.
Это не сопоставимый холодный benchmark импорта и не обещание
ускорения. Оба профиля созданы реальным импортёром; AUTO повторно
использовал поколения без COPY/пересоздания, старые сохранены.

Запросы через реальную read-only роль, 35 сценариев z14/z18/полный
extent, 5 interleaved repetitions; полный EWKB и JSONB без MVT/PNG.
Для 26 сценариев прямого физического дочернего запроса результат
**точно** совпал с запросом совместимого родителя (WKB, теги и поля
стиля). EXPLAIN подтвердил единственный scan osm_roads_major
для primary и osm_buildings для building. Пример p50 ms
(shared host, результаты разных парсеров могут отличаться):

| Запрос | Osmium parent | Osmium leaf | Flex |
|---|---:|---:|---:|
| z14 здания (442 объекта) | 24.825 | 8.580 | 16.704 |
| z14 основные дороги (56) | 9.836 | 1.845 | 27.658 |
| z18 здания (2) | 5.391 | 6.798 | 7.473 |
| z18 основные дороги (4) | 8.955 | 6.527 | 15.378 |
| Весь point набор | 182.240 | — | 59.518 |
| Весь line набор | 219.016 | — | 167.037 |
| Весь polygon набор | 320.742 | — | 58.171 |

**Вывод:** опция удобна для тематического доступа и полного сохранения
тегов, но не универсально быстрее и больше на диске. Flex остаётся
по умолчанию. Данные не синтетические; без экстраполяции на планету.

Нативный Rust renderer (существующая сборка, CPU) реально открыл
39 configured layers, выполнил clone-configured и сохранил
direct_sql=true, WMS GetMap EPSG:3857 по девяти стандартным слоям
вернул HTTP200, PNG 512×512 RGBA, 187,957 B, 17,505 цветов,
120 завершённых SQL запросов с 0 ошибками, кэш отключён. Каталог
и список слоёв вернули HTTP200. Не утверждаем готовность кешированного
Tegola/PBF или аппаратную GPU производительность; отдельный
специализированный point-domain механизм пока требует отдельной
аттестации этого профиля и переходит к консервативному варианту.
Не проверялись Docker build и полноценный UI.

Воспроизведение сравнительного benchmark после двух изолированных
импортов с сохранёнными поколениями:

    python examples/import/osmium_benchmark.py --dsn "host=127.0.0.1 port=5432 dbname=regional_test user=region_reader" --osmium-manifest /path/to/osmium/manifest.json --flex-manifest /path/to/flex/manifest.json --out /tmp/compare.json

Официальные источники:
[Osmium export](https://docs.osmcode.org/osmium/latest/osmium-export.html),
[индексы Osmium](https://docs.osmcode.org/osmium/latest/osmium-index-types.html),
[PostgreSQL LIST partitioning](https://www.postgresql.org/docs/17/ddl-partitioning.html).
OSM © contributors, ODbL 1.0.
