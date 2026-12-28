<h1 align="center">RustMap Studio</h1>
<p align="center"><strong>Независимый картографический сервер и студия на Rust</strong></p>
<p align="center">Rust · wgpu · PostGIS · GDAL · OpenLayers · React</p>
<p align="center"><a href="README.en.md" lang="en">English documentation</a></p>
<p align="center">
  <a href="#галерея-картографических-листов">Галерея</a> ·
  <a href="#единый-wms">WMS</a> ·
  <a href="#студия">Интерфейс</a> ·
  <a href="#запуск">Быстрый старт</a> ·
  <a href="#api">API</a> ·
  <a href="#документация">Документация</a> ·
  <a href="docs/CODE_LAYOUT.md">Структура кода</a> ·
  <a href="sdk/README.md">SDK</a>
</p>

<p align="center"><img src="docs/showcase/topographic/sheets/tula-scale-sequence.gif" width="640" alt="Четыре реальные советские карты Тулы, от 1:25 000 до 1:200 000"></p>

Картографический движок самостоятельно собирает тематические слои в один PNG: векторную геометрию, снимки, растры, отмывку рельефа, условные знаки и подписи. В браузере можно создать проект, подключить данные, настроить стиль без кода и экспортировать выбранную область или полноценный печатный лист. Готовые внешние картографические тайлы для собственного рендера не требуются.

| 12 реальных листов 2K | 58 зон Гаусса — Крюгера | До 10K одним PNG |
| :---: | :---: | :---: |
| 3 оформления · 4 масштаба | SK42 и GSK2011 | WMS и листы · CPU / wgpu |

## Галерея картографических листов

Тульская область, реальные серверные рендеры текущей серии. Все двенадцать изображений имеют **2000 × 2000 px** и доступны прямо на странице. Нажмите на карту для открытия полного изображения. WebP сжат без потерь; оригинальные PNG с DPI и метаданными проекции доступны [в архиве проверочного прогона](https://github.com/uia-zyx/rust-map-studio/actions/runs/51765193657/artifacts/17843018514). [Манифест файлов и точных параметров](docs/showcase/topographic/sheets/manifest.json).

Советский вариант использует фактическую разграфку Пулково 1942 / Гаусса — Крюгера (EPSG:28407), европейский и американский варианты здесь адаптированы к региону WGS 84 / UTM 37N (EPSG:32637). Это независимые гражданские оформления, не официальные листы картографических служб. В примере Тулы рельеф DEM пока не подключён.

### 1:25 000

<table>
<tr>
<td width="33%" valign="top"><a href="docs/showcase/topographic/sheets/soviet-25000.webp"><img src="docs/showcase/topographic/sheets/soviet-25000.webp" alt="Советский картографический лист Тулы 1:25000, 2000×2000" width="100%"></a><br><strong>Советский</strong><br>N-37-64-А-г · 97 DPI</td>
<td width="33%" valign="top"><a href="docs/showcase/topographic/sheets/european-25000.webp"><img src="docs/showcase/topographic/sheets/european-25000.webp" alt="Европейский картографический лист Тулы 1:25000, 2000×2000" width="100%"></a><br><strong>Европейский</strong><br>Метрический · 300 DPI</td>
<td width="33%" valign="top"><a href="docs/showcase/topographic/sheets/american-25000.webp"><img src="docs/showcase/topographic/sheets/american-25000.webp" alt="Американский картографический лист Тулы 1:25000, 2000×2000" width="100%"></a><br><strong>Американский</strong><br>7,5′ · 65 DPI</td>
</tr>
</table>

### 1:50 000

<table>
<tr>
<td width="33%" valign="top"><a href="docs/showcase/topographic/sheets/soviet-50000.webp"><img src="docs/showcase/topographic/sheets/soviet-50000.webp" alt="Советский картографический лист Тулы 1:50000, 2000×2000" width="100%"></a><br><strong>Советский</strong><br>N-37-64-А · 96 DPI</td>
<td width="33%" valign="top"><a href="docs/showcase/topographic/sheets/european-50000.webp"><img src="docs/showcase/topographic/sheets/european-50000.webp" alt="Европейский картографический лист Тулы 1:50000, 2000×2000" width="100%"></a><br><strong>Европейский</strong><br>Метрический · 300 DPI</td>
<td width="33%" valign="top"><a href="docs/showcase/topographic/sheets/american-50000.webp"><img src="docs/showcase/topographic/sheets/american-50000.webp" alt="Американский картографический лист Тулы 1:50000, 2000×2000" width="100%"></a><br><strong>Американский</strong><br>Метрический · 300 DPI</td>
</tr>
</table>

### 1:100 000

<table>
<tr>
<td width="33%" valign="top"><a href="docs/showcase/topographic/sheets/soviet-100000.webp"><img src="docs/showcase/topographic/sheets/soviet-100000.webp" alt="Советский картографический лист Тулы 1:100000, 2000×2000" width="100%"></a><br><strong>Советский</strong><br>N-37-64 · 97 DPI</td>
<td width="33%" valign="top"><a href="docs/showcase/topographic/sheets/european-100000.webp"><img src="docs/showcase/topographic/sheets/european-100000.webp" alt="Европейский картографический лист Тулы 1:100000, 2000×2000" width="100%"></a><br><strong>Европейский</strong><br>Метрический · 300 DPI</td>
<td width="33%" valign="top"><a href="docs/showcase/topographic/sheets/american-100000.webp"><img src="docs/showcase/topographic/sheets/american-100000.webp" alt="Американский картографический лист Тулы 1:100000, 2000×2000" width="100%"></a><br><strong>Американский</strong><br>30′×60′ · 64 DPI</td>
</tr>
</table>

### 1:200 000

<table>
<tr>
<td width="33%" valign="top"><a href="docs/showcase/topographic/sheets/soviet-200000.webp"><img src="docs/showcase/topographic/sheets/soviet-200000.webp" alt="Советский картографический лист Тулы 1:200000, 2000×2000" width="100%"></a><br><strong>Советский</strong><br>N-37-XIV · 96 DPI</td>
<td width="33%" valign="top"><a href="docs/showcase/topographic/sheets/european-200000.webp"><img src="docs/showcase/topographic/sheets/european-200000.webp" alt="Европейский картографический лист Тулы 1:200000, 2000×2000" width="100%"></a><br><strong>Европейский</strong><br>Метрический · 300 DPI</td>
<td width="33%" valign="top"><a href="docs/showcase/topographic/sheets/american-200000.webp"><img src="docs/showcase/topographic/sheets/american-200000.webp" alt="Американский картографический лист Тулы 1:200000, 2000×2000" width="100%"></a><br><strong>Американский</strong><br>Метрический · 300 DPI</td>
</tr>
</table>

Индексные листы сохраняют географические границы и физический масштаб; фактический DPI рассчитывается, если исходно выбранное разрешение недостаточно для запрошенного DPI. У произвольного метрического листа сохраняется выбранный DPI. Студия показывает эти параметры до экспорта.

## Единый WMS

<table>
<tr>
<td width="65%" valign="top"><a href="docs/showcase/topographic/wms/gsk2011-wms-2000.webp"><img src="docs/showcase/topographic/wms/gsk2011-wms-2000.webp" width="100%" alt="Обзор реального WMS 10000×10000, уменьшенный до 2000×2000"></a><br><strong>Одна область · один PNG</strong><br>Просмотр 2K из оригинала 10K.</td>
<td width="35%" valign="top"><a href="docs/showcase/topographic/wms/gsk2011-native-detail.webp"><img src="docs/showcase/topographic/wms/gsk2011-native-detail.webp" width="100%" alt="Фрагмент исходного WMS PNG в родном разрешении"></a><br><strong>Фрагмент оригинала</strong><br>Без масштабирования.</td>
</tr>
</table>

Реальный WMS-экспорт Тулы **10 000 × 10 000**, ГСК-2011 / Гаусса — Крюгера, зона 7 (EPSG:20907), отработал на CPU за 422,27 с в проверочном CI-прогоне. Для этого запроса использовано 1806 исходных тайлов z20, один ответ PNG 8 008 519 байт. Это измерение конкретной карты, не гарантия скорости на произвольном оборудовании. [Оригинал 10K и все листы](https://github.com/uia-zyx/rust-map-studio/actions/runs/51765193657/artifacts/17843018514).

В Studio: **Экспорт → WMS / XYZ** → выделить область → выбрать систему координат и зону → указать ширину/высоту → проверить план → скачать PNG. Сервер сам вычисляет координатные границы и порядок осей для WMS 1.1.1/1.3.0; пересечение несовместимой зоны отклоняется. Размер до 10K доступен только при подтверждённой сервером расширенной возможности, иначе действует безопасный прежний предел.

## Студия

<p align="center"><img src="docs/showcase/topographic/ui/studio-workflow.gif" width="100%" alt="Последовательность шести реальных экранов редактора: стили, лист, расчёт, WMS, SVG и гид"></p>

Последовательность снята с работающей React Studio в Chromium, с настоящим Rust CPU-сервером и демонстрационными геоданными. Это анимированная подборка реальных состояний интерфейса, не запись действий пользователя. Скриншоты интерфейса используют тестовый набор слоёв; карты Тулы выше отрисованы на реальных региональных данных.

<table>
<tr>
<td width="50%" valign="top"><a href="docs/showcase/topographic/ui/style-categories-desktop.webp"><img src="docs/showcase/topographic/ui/style-categories-desktop.webp" width="100%" alt="Реальный редактор стилевых категорий"></a><br><strong>Стили без кода</strong><br>Категории заливки, фильтры, редактирование слоёв.</td>
<td width="50%" valign="top"><a href="docs/showcase/topographic/ui/sheet-template-desktop.webp"><img src="docs/showcase/topographic/ui/sheet-template-desktop.webp" width="100%" alt="Три формата картографического листа в студии"></a><br><strong>Картографический лист</strong><br>Три оформления и параметры экспорта.</td>
</tr>
<tr>
<td width="50%" valign="top"><a href="docs/showcase/topographic/ui/sheet-plan-desktop.webp"><img src="docs/showcase/topographic/ui/sheet-plan-desktop.webp" width="100%" alt="Подтверждённый сервером план картографического листа"></a><br><strong>Проверенный план листа</strong><br>Границы, CRS, фактическое разрешение и масштаб.</td>
<td width="50%" valign="top"><a href="docs/showcase/topographic/ui/wms-projected-gsk2011-desktop.webp"><img src="docs/showcase/topographic/ui/wms-projected-gsk2011-desktop.webp" width="100%" alt="Подтверждённая зона ГСК-2011 и вывод одного PNG"></a><br><strong>Один WMS PNG</strong><br>Проверенная зона, BBOX и скачивание.</td>
</tr>
<tr>
<td width="50%" valign="top"><a href="docs/showcase/topographic/ui/vertex-editor-desktop.webp"><img src="docs/showcase/topographic/ui/vertex-editor-desktop.webp" width="100%" alt="Модальный редактор SVG и инструменты вершин"></a><br><strong>Редактор SVG</strong><br>Редактирование формы, узлов и узоров.</td>
<td width="50%" valign="top"><a href="docs/showcase/topographic/ui/guide-desktop.webp"><img src="docs/showcase/topographic/ui/guide-desktop.webp" width="100%" alt="Встроенный интерактивный гид студии"></a><br><strong>Интерактивный гид</strong><br>Пошаговые инструкции и переходы к инструментам.</td>
</tr>
</table>

<table>
<tr>
<td width="50%" align="center"><a href="docs/showcase/topographic/ui/sheet-template-mobile.webp"><img src="docs/showcase/topographic/ui/sheet-template-mobile.webp" width="290" alt="Мобильная студия: выбор формата листа"></a><br><strong>Мобильный экран</strong></td>
<td width="50%" align="center"><a href="docs/showcase/topographic/ui/sheet-gsk2011-index-mobile.webp"><img src="docs/showcase/topographic/ui/sheet-gsk2011-index-mobile.webp" width="290" alt="Мобильная студия: серверный план индексного листа ГСК-2011"></a><br><strong>Индексный лист ГСК-2011</strong></td>
</tr>
</table>

[Реальные скриншоты проверки](https://github.com/uia-zyx/rust-map-studio/actions/runs/51772803058/artifacts/17842744087) · [манифест изображений](docs/showcase/topographic/ui/manifest.json).

## Что умеет движок

| Данные и обработка | Картография | Выдача |
| --- | --- | --- |
| PostGIS, GeoJSON, GDAL, GeoTIFF, проектная библиотека данных | Фильтры и категории, SVG/PNG-символы, маски, генерализация и агрегация | Общий серверный XYZ PNG, единый WMS, ZIP-экспорт |
| Индексирование геометрии, ограниченные кэши данных и тайлов | Подписи точек, линий, областей, расстановка по приоритету, масштабная видимость | Листы 2K–10K, координатная сетка, масштаб, рамка и легенда |
| Рельеф, горизонтали, высотные точки, отмывка, цветные высоты | Смешивание слоёв, прозрачность, обводки, редактор векторных узоров | Реестр проекций, SK42/GSK2011/UTM, отдельный опциональный MVT-режим |

В основном режиме все видимые слои составляются сервером в общий PNG. Многослойный JSON/MVT-режим остаётся отдельной возможностью. Опциональный AI-ассистент формирует предложения по стилям проекта и не применяет их без проверки пользователя; внешний провайдер не включён по умолчанию.

CPU — независимый путь рендера. wgpu использует Vulkan или OpenGL для совместимых геометрических операций; подготовка геометрии, GDAL и сложные символы/подписи работают на CPU. Аппаратный GPU выбирается только после проверки. В CI подтверждён CPU и программные Vulkan/OpenGL; физические NVIDIA/AMD/Intel и конкретный Docker Desktop/WSL2 нужно проверить на вашей машине.

## Запуск

Необходимы Docker Compose 2.24.4+ и Python 3.10+. В корне один `compose.yml`.
Региональный пример использует два файла: `examples/compose.import.yml`
для импорта и `examples/compose.yml` для независимого запуска сервера.
CPU, WGPU NVIDIA/DRM, WSLg и CUDA выбираются из серверных профилей. Для автоматической проверки
устройств и безопасного переключения используйте launcher; не запускайте
все профили одновременно, так как рендереры используют общий порт.

Linux / WSL2:

**Самый простой запуск:** Windows — двойной щелчок по `start.cmd`; Linux/WSL — `./start.sh`. Выберите основную карту или готовый регион, затем Авто, CPU, WGPU или CUDA. Нужны Docker и Python 3.10+; браузер открывается только после успешной проверки сервера. Уже собранные образы используются без пересборки. Импорт региона выполняется отдельно, только при необходимости.

```sh
python3 tools/start_renderer.py
# Региональный пример — предварительно заполните examples/.env:
python3 tools/start_renderer.py --example --import-only
python3 tools/start_renderer.py --example
```

Короткий `examples/.env` содержит только основные параметры. Расширенные настройки хранятся в [справочнике](examples/.env.advanced), который не загружается автоматически. Свои значения и секреты можно указать в необязательном `.env.local`; [настройка и безопасное обновление](docs/configuration.md).

Windows PowerShell:

```powershell
py -3 tools/start_renderer.py
py -3 tools/start_renderer.py --example --import-only
py -3 tools/start_renderer.py --example
```

Откройте **http://localhost:8080/studio**. Справочник внутри — **/docs**. Порт настраивается через `MAP_PORT`.

```sh
# Только CPU
python3 tools/start_renderer.py --mode cpu
# Только подтверждённый аппаратный GPU, без тихого отката на CPU
python3 tools/start_renderer.py --require-gpu
# Диагностика, не запускающая renderer
python3 tools/start_renderer.py --probe-only
```

У CPU, WGPU и CUDA отдельные локальные теги: `map-tile-render-gpu:cpu-local`, `map-tile-render-gpu:wgpu-local`, `map-tile-render-gpu:cuda-local`. Авто и строгие WGPU-профили используют WGPU-тег. `--no-build` (старый `--skip-build`) запрещает сборку; отсутствующий стандартный тег можно создать из уже готового совместимого образа. Для обновления одного семейства: `python tools/start_renderer.py --mode cpu --build` (или `--mode wgpu`, `--mode cuda`). Параметры `MAP_CPU_IMAGE`, `MAP_WGPU_IMAGE`, `MAP_CUDA_IMAGE` можно переопределить отдельно; старый `MAP_RENDER_IMAGE` действует как резерв для WGPU/авто. Подробнее о папках и запуске — [здесь](docs/docker-start.md).

**Готовый образ из GitHub Release:** `python tools/start_renderer.py --release v1.2.3 --mode cpu` (пример версии). Для региона добавьте `--example`, для NVIDIA выберите `--mode cuda`. Локальная сборка не нужна; приватный GHCR требует входа. [Правила релизов и образы](docs/releases.md).

Launcher выбирает подходящий профиль одного Compose проекта после реальной проверки адаптера. Автоматический режим допускает CPU при отсутствии аппаратного адаптера; строгий GPU-режим сообщает об ошибке. Проекты и PostGIS volumes не удаляются при переключении. Обычный `docker compose up --build` запускает базовый серверный профиль без импорта; не запускайте все GPU-профили одновременно.

- [Региональный пример: ваш PBF, PostGIS, автоматический DEM и стили](examples/README.md)
- [Windows / WSL2 и GPU-диагностика](docs/windows-gpu.md)
- [Локальные проекты и сохранение данных](docs/PROJECT_STORAGE.md)
- [Защита HTTP, настройка хостов и reverse proxy](docs/request-security.md)

## API

Проектные API используют префикс `/api/projects/{slug}`. Без префикса обращения относятся к активной конфигурации.

| Маршрут | Назначение |
| --- | --- |
| `GET /healthz` | Состояние, фактический рендерер и адаптер |
| `GET /layers` | Каталог слоёв |
| `GET /tiles/{id}/{z}/{x}/{y}.png` | PNG слоя |
| `GET /composite/{z}/{x}/{y}.png` | Итоговая карта из слоёв |
| `GET /wms/capabilities`, `GET /wms/projections` | Возможности сервера и установленные CRS |
| `POST /wms/plan` | Проекция, зона, границы и расчёт исходного разрешения |
| `GET /wms?SERVICE=WMS&REQUEST=GetMap&…` | Изображение выбранной области |
| `GET /exports/sheets/capabilities`, `POST /exports/sheets/plan` | Допустимые серии, масштабы и план печатного листа |
| `POST /exports/sheets` | Оригинальный серверный PNG листа |
| `POST /exports/xyz` | ZIP тайлов |

Для проектируемого WMS сначала получите план и используйте возвращённый `wms_bbox`, не подставляйте географические градусы вместо метров. Простой GetMap для демонстрационной конфигурации:

```sh
curl 'http://localhost:8080/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&SRS=EPSG:3857&BBOX=4182000,7497000,4190000,7503000&WIDTH=512&HEIGHT=512&LAYERS=forest,roads,buildings&STYLES=&FORMAT=image/png&TRANSPARENT=TRUE' -o map.png
```

## Векторные MBTiles (настроенный серверный источник)

Локальный физический [MBTiles 1.3](https://github.com/mapbox/mbtiles-spec/blob/master/1.3/spec.md)
с `format=pbf`, `scheme=tms`, метаданными `minzoom`, `maxzoom` и `json.vector_layers`
подключается в конфигурации сервера без загрузки всего архива в память:

```json
{
  "id": "roads-local", "title": "Дороги MBTiles", "kind": "vector",
  "path": "store/vector/roads.mbtiles",
  "vector_mbtiles": {
    "layer": "roads", "fields": ["class", "rank", "name"],
    "filter": {"op": "eq", "column": "class", "value": "primary"}
  },
  "style": {"stroke": [0.8, 0.3, 0.1, 1], "width": 3}
}
```

`layer` — точное имя внутреннего слоя из `json.vector_layers`. `fields` —
явный список доступных скалярных свойств; остальные не передаются в Scene.
Фильтр типизирован по выбранным `String`/`Number`/`Boolean` полям, без SQL.
Действуют обычные условия, стиль и связанные стили проекта. После запуска
выберите этот настроенный слой в разделе «Данные → Слой серверной карты»;
редактор стиля работает с векторной геометрией, а не с готовым растровым тайлом.
Серверные/проектные API возвращают имя внутреннего слоя и разрешённые поля.
Дополнительный фильтр проекта доступен через его API; визуальный конструктор
фильтров MBTiles и загрузка векторного архива через браузер ещё не включены.

Первая реализация читает **только запрошенный нативный XYZ** из TMS-строки
`2^z−1−y`. Читаются обычный и gzip MVT 2.x; точки, многоточечные объекты, линии,
многочастные линии, полигоны и отверстия из [команд MVT](https://github.com/mapbox/vector-tile-spec/blob/master/2.1/README.md).
Векторный слой рисуется существующим Rust Scene с остальными данными в PNG
XYZ/WMS. Поддержаны плоские физические таблицы с уникальным индексом
`(zoom_level,tile_column,tile_row)`, архив до 8 ГиБ, PBF до 2 МиБ/8 МиБ после
распаковки, до 20 000 объектов/250 000 вершин на тайл. База открывается только
для чтения, immutable, без загрузки расширений, произвольных SQL и сетевых
источников; версия файла не меняется во время работы сервера. WAL требуется
предварительно завершить. Неверные данные возвращают ошибку; отсутствие
нативного тайла/слоя даёт прозрачное изображение. Масштабная видимость слоя
ограничивается объявленным диапазоном архива; overscale/underscale не имитируются.

Буфер геометрии, предоставленный исходным MVT, сохраняется; рендер обрезается
по границе данного тайла. Слияние соседних тайлов, глобальное устранение
дубликатов и подписи между тайлами не гарантируются. Геометрия за пределами
Web Mercator при пересечении антимеридиана/полюса отклоняется. Пока не
поддерживаются расширенные метатайлы, маски, выдача PBF, инспектор объектов,
постоянный дисковый кеш для проекта с этим источником и нормализованные SQLite
views. Нельзя выдавать их за нативный векторный рендер или незаметно заменять
режимом отдельных слоёв. Растровый MBTiles остаётся отдельной возможностью.

## Рельеф и стили

В [региональном примере](examples/README.md) укажите собственный OSM PBF;
импортёр вычислит реальную область данных и подготовит подходящий DEM,
цветной рельеф и горизонтали. Доступны [четыре гражданских пресета](examples/presets/README.md),
настройки [рельефа](docs/terrain.md) и исходных данных. Исходное разрешение
Copernicus GLO30 около 30 м; увеличение масштаба не создаёт новые измеренные высоты.

## Проверки

- [Реальный региональный CPU-прогон](https://github.com/uia-zyx/rust-map-studio/actions/runs/51765193657/artifacts/17843018514) — 12 листов Tula 2K, оригинал WMS 10K, реестр 213 установленных проекций и 58 GK зон, совпадение WMS 1.1.1/1.3.0 с правильным порядком осей и нулевая разница RGBA на контрольном сравнении прежнего и нового WMS.
- [Реальный Chromium Studio CI](https://github.com/uia-zyx/rust-map-studio/actions/runs/51772803058) — проверка desktop/mobile, отсутствие горизонтального переполнения карточек, экспорт PNG и фактический план проекции.
- [Основной CI](https://github.com/uia-zyx/rust-map-studio/actions) — Rust, frontend, Docker, пример PostGIS, проверки браузерного Studio.
- Рендеры в галерее относятся к проверенному серверному состоянию `06bc3e9`. При изменении данных, стиля и движка результаты могут отличаться.

## Ограничения

MVT — опциональный профиль геометрии, а не полная замена стилям MapLibre. Не заявляется полная совместимость с MapServer, WFS/WMTS, SLD или промышленная масштабируемость. Нет автоматического подтверждения физического GPU без испытания на целевой машине. Для WMS и индексных листов область должна укладываться в допустимую координатную зону. Исторический стиль — самостоятельная гражданская интерпретация, не официальная топографическая продукция. [Сравнительный аудит и план развития](docs/competitive-audit.md).

## Документация

| Раздел | Справочник |
| --- | --- |
| Проекты и источники | [Хранилище проектов](docs/PROJECT_STORAGE.md) · [Библиотека данных](docs/PROJECT_DATASETS.md) · [PostGIS](docs/postgis-catalog.md) · [Визуальные запросы](docs/VISUAL_QUERY.md) |
| Геометрия и оформление | [Масштабы](docs/SCALE_CARTOGRAPHY.md) · [Генерализация](docs/GENERALIZATION.md) · [Маски](docs/SPATIAL_MASKS.md) · [Агрегация](docs/BUILDING_AGGREGATION.md) · [Дороги](docs/ROAD_NETWORK_AND_EDITOR.md) |
| Подписи и символы | [Подписи](docs/LABELS.md) · [Шрифты](docs/label-fonts.md) · [Условные знаки](docs/CIVIL_SYMBOLS.md) · [SVG и узоры](docs/PATTERN_SYMBOLS.md) |
| Растры и выдача | [Рельеф](docs/terrain.md) · [Hillshade](docs/HILLSHADE.md) · [Общая композиция](docs/SHARED_COMPOSITION.md) · [XYZ ZIP](docs/xyz-export.md) · [MVT](docs/MVT_GEOMETRY.md) |
| AI, производительность | [GIS-ассистент](docs/GIS_AGENT.md) · [PDF-референсы](docs/pdf-vision.md) · [Кэширование](docs/performance-cache.md) |
| Сравнение | [Функциональный аудит](docs/competitive-audit.md) · [Сравнение тайловых серверов](docs/tile-server-comparison.md) |

## Источники данных

Картографическая визуализация создана собственным Rust-движком. Геоданные изображённой Тульской области: © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright), ODbL 1.0; региональная выгрузка Тулы — [OpenStreetMap France](https://download.openstreetmap.fr/extracts/russia/central_federal_district/). Источники, версии и обязательная атрибуция подробно описаны в примерах. Авторство геоданных сохранено на исходных листах.

Produced using Copernicus WorldDEM-30 © DLR e.V. 2010–2014 and © Airbus Defence and Space GmbH 2014–2018 provided under COPERNICUS by the European Union and ESA; all rights reserved. The organisations in charge of the Copernicus programme by law or by delegation do not incur any liability for any use of the Copernicus WorldDEM-30.


### Локальное дерево хранения

Основной Compose монтирует `store/` рядом с репозиторием:

```text
store/
  style/      # собственные конфигурации (MAP_CONFIG=/app/store/style/map.json)
  raster/     # GeoTIFF и снимки (/app/store/raster/...)
  vector/     # GeoJSON и векторные файлы (/app/store/vector/...)
  symbols/    # общие SVG и изображения
  projects/   # проекты Studio, стили и загруженные assets
```

Встроенный каталог `data/` содержит только исходные синтетические данные базового smoke demo, не пользовательское хранилище. Старую папку `projects/` не удаляем автоматически: после остановки renderer перенесите её пользовательское содержимое в пустой `store/projects/` либо укажите `MAP_PROJECTS_HOST_DIR=./projects`; аналогично можно указать `MAP_SYMBOLS_HOST_DIR=./projects/.patterns-demo` для сохранения старого общего каталога символов. Прочие каталоги store доступны только для чтения; проекты и символы — для записи. На Linux назначьте MAP_UID/MAP_GID по владельцу каталогов; Docker не переписывает права на хосте. См. [региональный пример и миграцию](examples/README.md).

### Инспектор объектов (только чтение)

В студии «Карта и стили → Объекты карты» нажмите на геометрию, затем выберите объект; «Таблица» показывает страницы до 50 записей сохранённого фильтра слоя, на всех масштабах. Для карты учитываются сохранённая видимость, диапазон масштаба, фильтры PostGIS и правила видимости объектов. Подсветка геометрии ограничена 1024 координатами; сложная геометрия может не вернуться. В первой версии геометрический поиск не выбирает подписи, точки с общей расстановкой, сложные сгруппированные/маскированные объекты и пиксели растра. Результат — не запрос цвета итогового PNG.

`GET /api/projects/<project>/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetFeatureInfo&CRS=EPSG:3857&BBOX=-100,-100,100,100&WIDTH=101&HEIGHT=101&LAYERS=<id>&QUERY_LAYERS=<id>&STYLES=&FORMAT=image/png&INFO_FORMAT=application/geo+json&I=50&J=50&FEATURE_COUNT=10` (для WMS 1.1.1: `SRS`, `X`, `Y`). `GET /api/projects/<project>/layers/<id>/attributes?offset=0&limit=20`. У корневой карты пути `/wms`, `/layers/<id>/attributes`. Только локальный оператор, не публичный viewer.

Администратор задаёт `MAP_FEATURE_INFO_COLUMNS` в окружении процесса/сервиса Docker (до 16 простых имён), по умолчанию допускаются только `name,category,class,kind,ref,osm_id,ele,ELEV,highway,building,natural,waterway`. Вложенные словари, ID записей и прочие поля не выдаются; строки ограничены 256 символами, ответ 2 МиБ. Для PostGIS страницы читаются в read-only транзакции с сохранённым фильтром и ограничением времени; это не транзакционный снимок между страницами. Не включайте чувствительные имена полей в список.

### Диагностика отрисовки слоёв

В режиме единой карты студия явно включает `recover_sources: true` в POST `/api/projects/<project>/composite/{z}/{x}/{y}.png` (корневой путь без префикса проекта). При недоступном подключении PostGIS, отсутствующей настроенной таблице/колонке геометрии, несовместимом сохранённом фильтре или превышении лимита источника сервер рисует остальные слои одним PNG в исходном порядке. Если необходимая маска не получена, зависимый слой не рисуется вообще, в том числе при инверсии. Некорректный запрос, запрещённый доступ, неизвестная ошибка, неподдерживаемая проекция или неопознанная ошибка GDAL остаются строгой ошибкой, а не скрытой потерей данных. Отсутствующий или пустой настроенный локальный растр и явное превышение времени GDAL получают отдельные безопасные коды; в интерактивном просмотре остальные слои сохраняются. Ошибки прав доступа, неподдерживаемые пути и форматы, неизвестные ошибки декодирования и ограничения временного хранилища не маскируются. Сервер может стартовать с отсутствующим либо пустым предварительно настроенным растровым файлом; загрузка новых файлов проекта по-прежнему строго валидируется. Повторный запрос с `fresh: true` также удаляет старый PNG отдельного растрового слоя. PostGIS повторяет только известный сбой соединения один раз с паузой 100 мс в прежнем 15-секундном лимите; запросы не перезапускаются, драйвер соединения остановится при отмене запроса.

Частичный ответ помечен `X-Map-Partial: true`, `X-Map-Diagnostic: <id>` и `Cache-Control: no-store`; он не попадает в кэш полного тайла. `GET /api/projects/<project>/diagnostics/<id>` возвращает безопасные коды ошибок и идентификаторы слоёв/источников только активного проекта (до 32 отчётов, 60 секунд). В UI видны предупреждение, ошибки рядом со слоями, зависимая маска и кнопка «Повторить запрос»; `fresh: true` в повторном POST обходит точный кэш PNG и запросов PostGIS. Если все активные слои отказали, выдаётся прозрачный PNG с явным признаком полной неудачи, а не успешная пустая карта. Обычный GET, WMS, XYZ ZIP и метатайлы остаются строгими; экспорт не получает частичные PNG от студии. Публичный пример отключает восстановление.

### Independent local raster window cache (opt-in)

`MAP_RASTER_SOURCE_CACHE_DIR` must be a dedicated private directory (0700).
In Docker examples or the root Compose, keep the default empty (disabled)
or set `MAP_RASTER_SOURCE_CACHE_DIR=/app/store/cache/raster-source-v1`
in the corresponding `.env`. This uses the existing writable host
`store/cache` bind; no database import or additional volume is required.
Set `MAP_RASTER_SOURCE_CACHE_EPOCH` to an operator-controlled data/engine revision,
`MAP_RASTER_SOURCE_CACHE_TTL_SECS` (1–86400, default 300), and
`MAP_RASTER_SOURCE_CACHE_MAX_MIB` (32–16384, default 512).
The cache retains exact GDAL-warped standalone GeoTIFF/COG windows and
derived PNGs separately. Illumination changes reuse the eligible elevation
window unless warp options differ; layer order/opacity never enter the raw key.
A changed local inode/size/mtime/ctime invalidates the source revision.
Sidecar-bearing rasters, other formats and non-Unix hosts bypass source caching.
Explicit fresh rendering refreshes the selected source window and output.
Bump the epoch on GDAL/PROJ upgrades or external data dependency changes.
The selected source cache replaces complete composite/layer PNG cache lookups
for raster-containing renders so old unversioned PNGs cannot hide source edits.
`/healthz` exposes aggregate counts without source paths. Public viewer is
excluded. Derived contour/elevation-vector indexing and analysis-tool windows
remain separate work; this cache does not invent elevation from RGB imagery.

### Поиск адресов на карте

Опциональный ручной поиск по месту через собственный либо авторизованный Nominatim-совместимый сервис; открытый OSMF Nominatim выключен по умолчанию и допускается только после явного локального решения оператора и чтения [правил](https://operations.osmfoundation.org/policies/nominatim/). [Настройка и ограничения](docs/place-search.md).

## HTTPS / SSL

Опциональный HTTPS без изменения CPU/GPU/CUDA: `python tools/start_renderer.py --https --mode cpu`. Локальный CA, доверие и публичный домен: [инструкция](docs/https.md).
