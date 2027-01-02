# Общие данные проекта

## Общее хранилище для всех проектов

В разделе **Данные → Хранилище файлов** откройте нужную папку: `store/vector`,
`store/raster` или `store/data`. Подключённый файл сохраняется в проекте как
ссылка `store:vector/name.geojson` (без копии). Папки `projects`, `cache`,
`generations`, скрытые файлы и символические ссылки не входят в каталог.
В `store/data` можно загрузить GeoJSON, GeoTIFF/COG или исходный OSM PBF;
остальные форматы требуют соответствующего импортёра. Новый PBF необходимо
подготовить Osmium, после чего существующие проверенные таблицы можно
подключить в проект. GeoTIFF с числовыми высотами можно назначить рельефом
3D, указав DTM/DSM и единицы измерения. В том же окне включена опция
«Добавить отмывку рельефа на 2D карту»: создаётся обычный редактируемый
слой освещения, использующий тот же физический файл и карты высот, без
копирования или предварительного создания полной растровой карты. Для 2D
вычисляется только окно тайла с соседним пикселем, чтобы градиенты не
обрывались на границе тайла. Режим освещения, прозрачность и смешивание
можно менять в свойствах слоя. Выбор автоматического 3D-рельефа не удаляет
уже подключённую 2D-отмывку; её можно убрать как обычный слой. Исходный
снимок можно подключать отдельно, если он действительно пригоден как
изображение. Проверка физического GeoTIFF, единиц, CRS, числового канала,
внутренних блоков/обзоров для больших DEM выполняется перед сохранением
и при повторном открытии после замены файла; цветное изображение не
превращается в искусственные высоты.

Пример 2D-источника (независимо от выбора 3D):

```json
{"kind":"asset","id":"terrain-shade","path":"store:raster/dem.tif",
 "elevation":{"path":"store:raster/dem.tif","units":"metres","surface_kind":"dtm"}}
```

Свойство `elevation` необязательно и проверяется только у явно объявленных
источников рельефа. Его путь должен совпадать с путем источника.

Сервер отдаёт только текущую страницу Проводника, а не все файлы. Открытие
папки просматривает её непосредственные дочерние элементы; поиск по всему
хранилищу выполняется на сервере, регистр букв не учитывается. Для каталога
нет фиксированного общего лимита количества файлов. Размер одной страницы
ограничен (12 в студии, до 128 по API), число одновременно выполняемых
сканирований ограничено двумя; полный поиск по большому диску может занять
время. Обе страничные операции хранят в памяти кандидатов только на одну
страницу и не открывают содержимое TIFF из других страниц. Результат —
состояние каталога на момент запроса, не неизменяемый снимок; после внешнего
изменения дерева используйте «Обновить файлы».

```text
GET /api/store/browse?folder=vector&limit=12
GET /api/store/browse?q=кавказ&limit=12
GET /api/store/browse?folder=vector&limit=12&after=<next_cursor>
```

Ответ: `entries`, `total`, `next_cursor`. Элемент папки имеет `kind: folder`,
`name`, относительный `path`; элемент файла — `kind: file`, `file` (ссылка,
размер, тип и состояние готовности). Курсор передаётся без изменения с
кодированием URL. Старый `GET /api/store/files?limit=…&after=…` сохраняет
свой формат и теперь тоже использует постраничное чтение с ограниченной
памятью. Операторские права и проверка физического файла остаются обязательными.
Лимиты конкретных импортёров и форматов от этого не меняются.

## Изолированная библиотека одного проекта

В студии выберите проект → **Источники и группы** → **Загрузить данные в проект**.
Загрузка сохраняет файл в библиотеке текущего проекта, но не изменяет карту.
После загрузки выберите источник, назначьте ему алиас и нажмите «Добавить
источник». Один источник может обслуживать любое допустимое число слоёв с
разным оформлением и масштабом. После добавления слоёв активируйте изменения.

| Формат | Проверки и ограничения |
|---|---|
| GeoJSON `.geojson` | RFC 7946, WGS84 lon/lat, UTF-8; до 8 MiB, 100 000 объектов, 250 000 координат и 10 000 координат на полигон, до 8 вложений геометрии. Проверяется структура, допустимые координаты, замкнутость колец и подготовка Scene, не заявляется полный OGC topology repair. |
| GeoTIFF `.tif`, `.tiff` | Физический TIFF с CRS и непустой аффинной привязкой; 1–4 Byte-канала, до 32 MiB и 16 777 216 ячеек. GDAL GTiff metadata и реальная перепроекция/кодировка тестового PNG. CRS должен преобразовываться в WGS84; негеопривязанные снимки отклоняются. |

Ограничение библиотеки: 64 импортированных файла и 256 MiB на проект. Существующий лимит активных уникальных GeoJSON — 8 MiB, активных TIFF — 256 MiB, 32 MiB на файл. Один файл, подключённый разными алиасами, считается один раз. Ограничения не повышают лимиты проекта/слоёв/рендера. Путь строится сервером из безопасного имени и отпечатка содержимого; одинаковые имя и байты повторно используют файл, изменённые байты дают новый путь. Существующие файлы не перезаписываются. Явное удаление алиаса из черновика не удаляет данные.

```bash
curl -X POST 'http://localhost:8080/api/projects/my-map/assets/import?name=parks.geojson' \
  -H 'Content-Type: application/octet-stream' --data-binary @parks.geojson
```

Ответ: `path`, `size_bytes`, `created`, метаданные (тип геометрии, число
объектов и CRS или размеры, число каналов и охват WGS84). После загрузки
`GET /api/projects/my-map/assets` возвращает относительные пути и размеры.
Активный проект ссылается на `{"kind":"asset","id":"parks","path":"data/uploads/...geojson"}`.
Импорт, активация и отрисовка проверяют границы проекта. Нет внешнего URL,
произвольного SQL, открытого доступа к внутреннему диску или клиентского
параметра GDAL; загрузка ограничена по времени, размеру и числу параллельных
операций. Сервис, как и остальная студия, доверяет авторизованному оператору,
не является многопользовательской границей безопасности; используйте частную
сеть или проверяющий права прокси. Администратор контролирует место на диске.

Не принимаются обычные PNG/JPEG без привязки, VRT, архивы, произвольные GDAL
драйверы и многослойные контейнеры. Следующие самостоятельные варианты —
GeoPackage с явным выбором слоя и проверкой содержимого, KML без внешних
NetworkLink и ZIP Shapefile со строгим перечнем sidecar-имен/путей и лимитом
распаковки; пока это **не** возможности загрузки студии. Источники,
настроенные серверным оператором до появления библиотеки, продолжают работать.

### Raster MBTiles tiles as project layers

In **Data → Upload file to library**, select a flat physical `.mbtiles`
archive (PNG or JPEG, TMS rows in EPSG:3857, 256 × 256 pixels). Add the
file as a source, then add a layer and change its order, opacity and blend
mode as for raster imagery. The result uses the server renderer, including
ordinary shared XYZ/WMS PNG; missing raster coverage is transparent.

Project uploads accept at most 32 MiB input, 4096 tiles, zooms 0–22 and
1 MiB per tile. The archive is checked read-only and rebuilt into a fresh
flat SQLite file with lossless RGBA PNG tiles (JPEG is decoded once; no
additional lossy compression). The normalized file must also fit 32 MiB,
so some JPEG archives exceed the output quota. Arbitrary SQL/views,
virtual/generated columns, duplicate coordinates, mismatched MIME,
unsupported sizes and XYZ row schemes are rejected. The original database
and arbitrary metadata are not passed to GDAL. Standard declared bounds
may restrict the actual envelope; otherwise bounds are derived from
tiles. GDAL selects/resamples available raster overviews. No tiles are
downloaded, and archive uploads remain isolated by project.

Large administrator-configured local raster MBTiles remain usable via
ordinary configured `kind: raster` paths trusted by the operator.
Vector MVT MBTiles and normalized/view-based MBTiles are not supported
by this upload profile. They require a separate native tiled-vector
adapter, not rasterization of vector attributes.
