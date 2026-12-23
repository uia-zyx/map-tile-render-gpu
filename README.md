# Map Tile Render GPU

Сервер картографической отрисовки на Rust. Первый рабочий этап собственного движка, не полная замена MapServer.

## Запуск

```sh
docker compose up --build
# http://localhost:8080
```

Один контейнер обслуживает Rust API и production React + TypeScript + OpenLayers веб-интерфейс (сборка Vite во втором этапе Docker). Порт меняется через `MAP_PORT`. Без аппаратного GPU доступен отдельный CPU-растеризатор: `MAP_RENDERER=cpu docker compose up --build`. Автоматический режим использует доступный GPU-адаптер или, при его отсутствии, CPU. Программный Vulkan/OpenGL адаптер обозначается в `/healthz` как software, это не аппаратное ускорение.

Для Linux с настроенным драйвером и /dev/dri:

```sh
RENDER_GROUP_ID=$(getent group render | cut -d: -f3) \
VIDEO_GROUP_ID=$(getent group video | cut -d: -f3) \
docker compose -f compose.yml -f compose.gpu.yml up --build
```

Используйте фактические группы вашего хоста. NVIDIA и другие платформы требуют соответствующей настройки драйвера/контейнера; не проверены на физическом GPU.

Из исходников: Node.js 22+, `npm ci --prefix web && npm run build --prefix web`, Rust 1.89+, `cargo run --locked --release`. Rust автоматически обслуживает `web/dist`, либо путь из `MAP_WEB_DIST`. Только для локальных Rust-тестов без frontend build доступен встроенный legacy UI, при использовании векторных/растровых GDAL источников также установите `gdal-bin`. `MAP_CONFIG=/path/config.json`, `MAP_BIND=127.0.0.1:8080`, `MAP_RENDERER=auto|gpu|cpu`, `MAP_GPU_BACKEND=auto|vulkan|gl`. Не используйте открытый публичный сервер с недоверенным конфигом. Настройте TLS, аутентификацию и лимиты на reverse proxy.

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

[Каталог PostGIS и типизированные фильтры](docs/postgis-catalog.md), [Подписи, изолинии и штриховые линии](docs/LABELS.md), [Гражданские условные знаки, обводки и штриховка](docs/CIVIL_SYMBOLS.md). Подписи рисуются CPU-растеризатором DejaVu Sans (Linux пакет fonts-dejavu-core), векторная геометрия может использовать GPU.

Веб-документация: http://localhost:8080/docs. [Потоковый экспорт XYZ в ZIP](docs/xyz-export.md) поддерживает до 4096 layer×tile с manifest.json и частичными результатами.

```sh
curl http://localhost:8080/healthz
curl http://localhost:8080/layers
curl 'http://localhost:8080/tiles/buildings/14/9903/5122.png?renderer=cpu' -o tile.png
curl 'http://localhost:8080/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetCapabilities'
curl 'http://localhost:8080/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&SRS=EPSG:3857&BBOX=4182000,7497000,4190000,7503000&WIDTH=512&HEIGHT=512&LAYERS=forest,roads,buildings&STYLES=&FORMAT=image/png&TRANSPARENT=TRUE' -o map.png
```

`GET /tiles/{layer}/{z}/{x}/{y}.png?renderer=auto|gpu|cpu` — пер-тайловый рендерер. `style` параметр принимает URL encoded JSON, например `{"fill":[0.4,0.6,0.2,0.8],"stroke":[0.1,0.2,0.1,1],"width":2,"radius":4,"generalize":true}`. Цвета 0..1, ширина/радиус 0..64.

## Источники и конфигурация

См. `config.json`. Локальные векторные слои в /layers содержат фактический тип геометрии, число записей с геометрией и количество геометрических частей. Для PostGIS тип доступен при запросе метаданных таблицы, общее количество не вычисляется дорогостоящим COUNT. Каждый слой имеет id, title, kind (geojson/vector/postgis/raster/hillshade), path или dsn_env/table/geometry_column, диапазон zoom, opacity, visible, style. Пути относительно файла конфигурации. Для собственных данных смонтируйте каталог с конфигом и данными read-only и задайте MAP_CONFIG. Пример PostGIS слоя:
```json
{"id":"buildings","title":"Buildings","kind":"postgis","dsn_env":"MAP_DB_DSN","table":"public.buildings","geometry_column":"geom"}
```
Настройте GiST индекс на геометрии, единый валидный SRID, роль только SELECT, таймауты запросов. Пример не содержит действующих данных или credentials.

## Ограничения и план развития

- Нет MVT/PBF, WMTS, WFS, GetFeatureInfo, SLD, QGIS/MapServer mapfile, внешних WMS/XYZ адаптеров, растровой GPU перепроекции, штриховок/сложных условных знаков, полноценного topology-aware dissolve/union, редактирования геометрии/трансформаций, многопроекционного WMS. GeoJSON через антимеридиан должен быть предварительно разбит согласно RFC 7946.
- Набор слоёв сейчас ограничен 128; локальный вектор загружается в память, PostGIS отбирается per tile. Миллионы объектов требуют MVT/пространственного SQL persistence, сегментированных индексов, кэшей и load testing; миллионы слоёв требуют каталога/пагинации, а не одного JSON. Не заявляется промышленная масштабируемость.
- Следующие этапы: типизированные правила/map styles (группы, min/max zoom, fallback, фильтры по свойствам, легенды), расширенная типографика и сложные карты условных знаков, истинная картографическая генерализация и пространства с различными CRS; WMS/XYZ серверные sources, тайловый экспорт больших областей через bounded очередь; GPU compute для растра и геометрии, reusable GPU batch buffers, профилирование.
- OpenAI-compatible style generator реализован как выключенная по умолчанию опция (см. ниже). MCP интеграция остаётся следующим этапом; внешний провайдер не вызывается без явной настройки и запроса оператора.
- Физический Vulkan GPU, NVIDIA, реальная PostGIS production БД, Docker runtime необходимо отдельно проверять на целевом хосте. См. CI.

## Проверки

Расширенный редактор условных знаков: составные линии (casing + inner stroke), штриховка полигонов (глобальная фаза между XYZ, отверстия), четыре формы точечных знаков с привязкой center/bottom, перевод мм в пиксели. `MAP_CONFIG=config.civil.example.json` (локально) или `MAP_CONFIG=/app/config.civil.example.json docker compose up --build` — оригинальный демонстрационный пресет, вдохновлённый топографической картографией; не полная реализация официальных условных знаков 1983 года.

Локально проверено: Rust compile/build; 13 реальных тестов + 1 условный тест PostGIS без настроенной БД; native wgpu Vulkan и OpenGL (Mesa llvmpipe 25.0.7, программный GPU, не физический) повторная отрисовка/очистка/отверстия/прозрачность; HTTP XYZ/стили/WMS и веб-страница. Docker build/run подтверждён в [CI #1](https://github.com/uia-zyx/map-tile-render-gpu/actions/runs/51405868328) (CPU контейнер, /healthz, /layers и /). Для PostGIS integration используйте отдельную тестовую БД и MAP_TILE_TEST_POSTGIS_DSN (без секретов в репозитории).


```sh
cargo test --locked
MAP_TEST_GPU=1 cargo test --locked --test render -- --nocapture
MAP_RENDERER=cpu cargo run --locked
python tests/http_smoke.py http://localhost:8080
```

Дополнительный браузерный тест реального React/Rust entrypoint: после сборки frontend и Rust установите Playwright + Chromium и запустите `python web/tests/real_backend_smoke.py` (или задайте `MAP_CHROMIUM` на свой браузер). Скрипт запускает отдельный локальный сервер, проверяет реальные PNG и наборы контролов для геометрии, сохраняет скриншоты.

## Опциональный ИИ-редактор стиля

По умолчанию ИИ не включён в сборку. Чтобы включить провайдера формата OpenAI Chat Completions:

```bash
cargo run --locked --features ai-provider
# Docker: требуется сборка с фичей. Запускать в приватной сети/за
# аутентифицированным прокси, не выставляя AI endpoint в публичный Интернет.
docker build --build-arg MAP_FEATURES=ai-provider -t map-tile-render-gpu-ai .
docker run --rm -p 127.0.0.1:8080:8080 --env-file .env.ai map-tile-render-gpu-ai
# Или отдельный Compose, без изменения обычного compose.yml:
cp .env.ai.example .env.ai
# Заполнить модель и ключ, явно поставить MAP_AI_ENABLE=1 в .env.ai
docker compose -f compose.ai.yml up --build
```

Переменные окружения сервера (секреты не помещать в config.json и Git):

| Переменная | Значение |
|---|---|
| `MAP_AI_ENABLE` | `1` — явное включение, иначе отключено |
| `MAP_AI_BASE_URL` | базовый URL API, например `https://api.openai.com/v1` (без query, userinfo, fragment) |
| `MAP_AI_MODEL` | модель, разрешённая конфигурацией конкретного провайдера |
| `MAP_AI_API_KEY` | ключ только на сервере; рекомендуется локальный игнорируемый `.env.ai` или менеджер секретов |
| `MAP_AI_FORMAT` | `json_schema` (по умолчанию) или `json_object` для совместимого сервера |
| `MAP_AI_TOKEN_FIELD` | `max_completion_tokens` (по умолчанию) или `max_tokens` для совместимого сервера |
| `MAP_AI_MAX_COMPLETION_TOKENS` | 128–2048, по умолчанию 768 |
| `MAP_AI_TIMEOUT_SECS` | 5–60, по умолчанию 20 секунд |
| `MAP_AI_REQUESTS_PER_MINUTE` | 1–30, по умолчанию 6 на процесс, один активный запрос |
| `MAP_AI_ALLOW_HTTP` | `1` только если доверенный локальный провайдер не поддерживает TLS; для внешних провайдеров оставлять выключенным |

`GET /ai/style/status` возвращает только флаг доступности. В редакторе векторного слоя блок «ИИ · предложить стиль» делает явный запрос `POST /ai/style/generate` с JSON:

```json
{"layer_id":"forest","description":"Лес оливковым цветом с мягкой тонкой обводкой","current_style":{"fill":[0.18,0.55,0.39,0.85],"stroke":[0.1,0.27,0.21,1],"width":1.6,"point":[0.95,0.58,0.2,1],"radius":5,"generalize":true}}
```

Ответ `{"style":{...},"preview_only":true}` — только предложение. UI показывает параметры, а оператор вручную подставляет их в редактор и отдельно применяет к тайлам; сохранение шаблона — отдельное действие. Ни конфигурация сервера, ни данные не изменяются автоматически. Для внешнего сервиса отправляются текст оператора, тип источника и численные параметры стиля; геометрия, координаты, атрибуты, идентификаторы/названия слоя, пути и DSN не отправляются. Не вводите секреты в описание. Включение платного ИИ следует выполнять только в доверенной сети/за аутентифицированным reverse-proxy: ограничение частоты и запрет cross-site не являются аутентификацией.

Модуль запрашивает структурированный JSON (см. [официальный формат Structured Outputs](https://developers.openai.com/api/docs/guides/structured-outputs)), самостоятельно проверяет все шесть обязательных полей, типы, диапазоны, отсутствие лишних полей и незавершённых/отказных ответов. Ограничены вход 16 КиБ, описание 1000 символов, ответ 64 КиБ, время и число запросов. Нет переадресаций, автоматических повторов, инструментов модели, MCP вызовов или реальных сетевых тестов к внешнему провайдеру. MCP — отдельный будущий модуль с allowlist инструментов и явным подтверждением действий.
