# Map Tile Render GPU

Сервер картографической отрисовки на Rust. Первый рабочий этап собственного движка, не полная замена MapServer.

## Запуск

```sh
docker compose up --build
# http://localhost:8080
```

Один контейнер обслуживает Rust API и встроенный веб-интерфейс. Порт меняется через `MAP_PORT`. Без аппаратного GPU доступен отдельный CPU-растеризатор: `MAP_RENDERER=cpu docker compose up --build`. Автоматический режим использует доступный GPU-адаптер или, при его отсутствии, CPU. Программный Vulkan/OpenGL адаптер обозначается в `/healthz` как software, это не аппаратное ускорение.

Для Linux с настроенным драйвером и /dev/dri:

```sh
RENDER_GROUP_ID=$(getent group render | cut -d: -f3) \
VIDEO_GROUP_ID=$(getent group video | cut -d: -f3) \
docker compose -f compose.yml -f compose.gpu.yml up --build
```

Используйте фактические группы вашего хоста. NVIDIA и другие платформы требуют соответствующей настройки драйвера/контейнера; не проверены на физическом GPU.

Из исходников: Rust 1.89+, `cargo run --locked --release`, при использовании векторных/растровых GDAL источников также установите `gdal-bin`. `MAP_CONFIG=/path/config.json`, `MAP_BIND=127.0.0.1:8080`, `MAP_RENDERER=auto|gpu|cpu`, `MAP_GPU_BACKEND=auto|vulkan|gl`. Не используйте открытый публичный сервер с недоверенным конфигом. Настройте TLS, аутентификацию и лимиты на reverse proxy.

## Реализовано

- XYZ PNG 256×256, EPSG:3857, z0–22, координаты XYZ от верхнего левого угла.
- GeoJSON (RFC 7946): точки, линии, полигоны с отверстиями, multi-геометрии и коллекции. CPU подготавливает геометрию, пространственный R-tree отбирает пересекающиеся объекты; wgpu рисует пространственно отобранную геометрию на offscreen текстуре с 4x MSAA. CPU растеризатор выполняет тот же набор треугольников, четыре субпиксельных сэмпла и прозрачное наложение.
- Vulkan/OpenGL backend выбирается настройкой wgpu; RGB+alpha PNG с корректным straight alpha.
- Локальные векторные форматы GDAL/OGR, например GPKG/SHP, перепроецируются в WGS84; PostGIS пространственный запрос по bbox с ограничением размера, источник задаётся в конфиге. PostGIS NoTLS только внутри доверенной закрытой сети; логин/пароль в переменной среды.
- Растры GeoTIFF/COG и поддерживаемые GDAL форматы, GDAL warp в EPSG:3857, PNG; hillshade из DEM. Это GDAL CPU обработка, не GPU raster warp.
- Редактор стиля: fill/stroke/point RGBA, толщина/радиус в пикселях, прозрачность, локальные шаблоны, порядок и видимость слоёв. Серверное конфигурирование через JSON; изменения просмотра в браузере не меняют серверный конфиг.
- Упрощение линий (0.5 px), агрегация лишь явно помеченных `building` маленьких полигонов (до 2.5 px) по глобально выровненной 4 px сетке на z≤13; одиночные здания сохраняются. Это ограниченная эвристика, не топологически полная генерализация.
- Стилизованный демонстрационный набор данных (не реальные геоданные), топографическая цветовая палитра и условный рельеф. Вдохновлён советскими картографическими принципами, не сертифицированный топографический лист. См. [ГКИНП 05-029-84 §44/48](https://files.stroyinf.ru/Data2/1/4293849/4293849307.htm) и [условные знаки 1983 г.](https://eztf.lu.lv/fileadmin/user_upload/lu_portal/projekti/gzzf/Kartes/Apzimejumi_un_informacija/symbols_25k.pdf).
- WMS 1.1.1/1.3.0 ограниченного профиля: GetCapabilities, GetMap, EPSG:3857, PNG до 2048×2048 и не более 128 операций layer×tile; произвольная область в 3857 composited из XYZ. Не заявляется полный стандарт OGC: [WMS](https://www.ogc.org/standards/wms/).
- Кеш 256 обычных PNG тайлов, TTL 30 секунд; пользовательские варианты стиля не кешируются сервером, чтобы не вытеснять обычные тайлы. До восьми параллельных задач; остальным HTTP 503 (повторить). Невалидные координаты/стили возвращают 400.

## API

```sh
curl http://localhost:8080/healthz
curl http://localhost:8080/layers
curl 'http://localhost:8080/tiles/buildings/14/9903/5122.png?renderer=cpu' -o tile.png
curl 'http://localhost:8080/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetCapabilities'
curl 'http://localhost:8080/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&SRS=EPSG:3857&BBOX=4182000,7497000,4190000,7503000&WIDTH=512&HEIGHT=512&LAYERS=forest,roads,buildings&STYLES=&FORMAT=image/png&TRANSPARENT=TRUE' -o map.png
```

`GET /tiles/{layer}/{z}/{x}/{y}.png?renderer=auto|gpu|cpu` — пер-тайловый рендерер. `style` параметр принимает URL encoded JSON, например `{"fill":[0.4,0.6,0.2,0.8],"stroke":[0.1,0.2,0.1,1],"width":2,"radius":4,"generalize":true}`. Цвета 0..1, ширина/радиус 0..64.

## Источники и конфигурация

См. `config.json`. Каждый слой имеет id, title, kind (geojson/vector/postgis/raster/hillshade), path или dsn_env/table/geometry_column, диапазон zoom, opacity, visible, style. Пути относительно файла конфигурации. Для собственных данных смонтируйте каталог с конфигом и данными read-only и задайте MAP_CONFIG. Пример PostGIS слоя:
```json
{"id":"buildings","title":"Buildings","kind":"postgis","dsn_env":"MAP_DB_DSN","table":"public.buildings","geometry_column":"geom"}
```
Настройте GiST индекс на геометрии, единый валидный SRID, роль только SELECT, таймауты запросов. Пример не содержит действующих данных или credentials.

## Ограничения и план развития

- Нет MVT/PBF, WMTS, WFS, GetFeatureInfo, SLD, QGIS/MapServer mapfile, внешних WMS/XYZ адаптеров, растровой GPU перепроекции, надписей/глифов/коллизий, штриховок/сложных условных знаков, полноценного topology-aware dissolve/union, редактирования геометрии/трансформаций, многопроекционного WMS. GeoJSON через антимеридиан должен быть предварительно разбит согласно RFC 7946.
- Набор слоёв сейчас ограничен 128; локальный вектор загружается в память, PostGIS отбирается per tile. Миллионы объектов требуют MVT/пространственного SQL persistence, сегментированных индексов, кэшей и load testing; миллионы слоёв требуют каталога/пагинации, а не одного JSON. Не заявляется промышленная масштабируемость.
- Следующие этапы: типизированные правила/map styles (группы, min/max zoom, fallback, фильтры по свойствам, легенды), рендер текста, истинная картографическая генерализация и пространства с различными CRS; WMS/XYZ серверные sources, тайловый экспорт больших областей через bounded очередь; GPU compute для растра и геометрии, reusable GPU batch buffers, профилирование.
- AI style generator: опциональный OpenAI-compatible provider или MCP (серверный конфиг, хранение ключей в env, строгая схема результата, лимиты, только preview, подтверждение перед сохранением). В данной версии нет сетевых вызовов к AI и никакие ключи не запрашиваются.
- Физический Vulkan GPU, NVIDIA, реальная PostGIS production БД, Docker runtime необходимо отдельно проверять на целевом хосте. См. CI.

## Проверки

Локально проверено: Rust compile/build; 13 реальных тестов + 1 условный тест PostGIS без настроенной БД; native wgpu Vulkan и OpenGL (Mesa llvmpipe 25.0.7, программный GPU, не физический) повторная отрисовка/очистка/отверстия/прозрачность; HTTP XYZ/стили/WMS и веб-страница. Docker build/run подтверждён в [CI #1](https://github.com/uia-zyx/map-tile-render-gpu/actions/runs/51405868328) (CPU контейнер, /healthz, /layers и /). Для PostGIS integration используйте отдельную тестовую БД и MAP_TILE_TEST_POSTGIS_DSN (без секретов в репозитории).


```sh
cargo test --locked
MAP_TEST_GPU=1 cargo test --locked --test render -- --nocapture
MAP_RENDERER=cpu cargo run --locked
python tests/http_smoke.py http://localhost:8080
```
