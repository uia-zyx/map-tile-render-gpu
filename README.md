<h1 align="center">MAP TILE RENDER GPU</h1>
<p align="center"><strong>Картографический сервер и студия пространственных данных</strong></p>
<p align="center">Rust · wgpu · PostGIS · GDAL · OpenLayers · React</p>
<p align="center">
  <a href="#галерея-карт">Галерея</a> ·
  <a href="#видеодемонстрация">Видео</a> ·
  <a href="#запуск">Быстрый старт</a> ·
  <a href="#api">API</a> ·
  <a href="docs/competitive-audit.md">Сравнение с другими серверами</a>
</p>

<p align="center"><a href="docs/showcase/overview.webp"><img src="docs/showcase/hero.webp" alt="Монако: рельеф, горизонтали, застройка и побережье Средиземного моря — реальный WMS-рендер" width="100%"></a></p>

**От исходных геоданных к читаемой карте.** Независимый собственный Rust-движок отрисовывает XYZ-тайлы, WMS-изображения и картографические листы из локальных файлов или PostGIS. Рендер не зависит от сторонних готовых карт. В браузерной студии можно организовать слои, настроить символы, генерализацию, подписи и отмывку рельефа, сохранить проект и экспортировать карту. Геометрия поддерживает CPU- и wgpu-рендер; сложные символы, подписи и GDAL-обработка выполняются на CPU.

| 26 тематических слоёв в примере | 10 536 геометрий в примере Монако | XYZ / WMS / ZIP |
| :---: | :---: | :---: |
| 4 пресета · 66 автоматических знаков | 15 новых WMS-панелей · горизонтали 20 / 100 м | Проекции, масштабы и листы |

## Картографические листы и WMS

В Studio откройте **Экспорт → Картографический лист**. Выберите советское, европейское или американское оформление, масштаб 1:25 000, 1:50 000, 1:100 000 или 1:200 000 (также 1:24 000 для формата 7,5′), разрешение 2K–10K. Серверная разграфка показывает номенклатуру и реальный DPI, если серия поддерживается; произвольный метрический лист не выдаётся за официальную серию. Сервер подтверждает реальную координатную зону, границы, физический масштаб и DPI, затем формирует оригинальный PNG с рамкой, координатной сеткой, легендой и масштабом. Это независимые гражданские стили, а не официальные карты государственных служб.

| Реальный пример Тулы | Система координат | Подтверждённый оригинал |
| :--- | :--- | :--- |
| Советский лист | Пулково 1942 / Гаусс — Крюгер, зона 7 | 3000 × 3000 px |
| Европейский адаптированный лист | WGS 84 / UTM 37N | 3000 × 3000 px |
| Американский адаптированный квадрангл 7,5′ | WGS 84 / UTM 37N, не NAD83 | 10000 × 10000 px |

[Скачать три реальных PNG из проверочного прогона](https://github.com/uia-zyx/map-tile-render-gpu/actions/runs/51757624594/artifacts/17839068899). Исходные данные и атрибуция сохранены в результатах. Для другого масштаба или координат используйте план листа в Studio.

**Экспорт → WMS / XYZ** предназначен для одной выбранной области и независимых ширины/высоты PNG. При подтверждённом сервером расширенном WMS доступны размеры до 10 000 × 10 000 px; региональная проекция и зона выбираются по установленному реестру. Один GetMap возвращает одну картинку — без клиентской сборки тайлов.

## Галерея карт

Реальные результаты отрисовки закреплённой выгрузки Монако и Copernicus GLO30 DSM, без декоративной имитации карты. Нажмите на изображение, чтобы открыть его крупнее.

<table>
<tr>
<td width="50%" valign="top"><a href="docs/showcase/overview.webp"><img src="docs/showcase/overview.webp" alt="Обзорная топографическая карта Монако z15" width="100%"></a><br><strong>Топография · z15</strong><br>Берег, дороги, здания и теневой рельеф.</td>
<td width="50%" valign="top"><a href="docs/showcase/terrain.webp"><img src="docs/showcase/terrain.webp" alt="Цветной рельеф и горизонтали Монако" width="100%"></a><br><strong>Высотная модель · z15</strong><br>Цветовая шкала, прозрачная отмывка и горизонтали.</td>
</tr>
<tr>
<td width="50%" valign="top"><a href="docs/showcase/detail.webp"><img src="docs/showcase/detail.webp" alt="Городская топографическая карта Монте-Карло z18" width="100%"></a><br><strong>Город · z18</strong><br>Застройка, транспорт, зелёные зоны и условные знаки.</td>
<td width="50%" valign="top"><a href="docs/showcase/streets-z19.webp"><img src="docs/showcase/streets-z19.webp" alt="Детали улиц Монте-Карло на z19" width="100%"></a><br><strong>Улица · z19</strong><br>Мелкие объекты, входы, деревья и локальные подписи.</td>
</tr>
</table>

### Сравнение четырёх пресетов

Три одинаковых окна карты для каждого стиля: обзор, средний масштаб и городская детализация. **12 новых реальных WMS-рендеров**, с настройками каждого пресета, включая генерализацию по масштабу и рельеф там, где он включён. Все панели имеют исходные 768 × 512 пикселей; карты не растянуты и не нарисованы вручную. Нажмите на любую для просмотра в полном размере.

#### Монако с высоты · Z15

Общий вид берега, рельефа и дорожной сети.

<table>
<tr>
<td width="50%" valign="top"><a href="docs/showcase/gallery/russian-topo-z15.webp"><img src="docs/showcase/gallery/russian-topo-z15.webp" alt="Русская топография — Монако с высоты · Z15" width="100%"></a><br><strong>Русская топография</strong><br>Коричневые кварталы, чёрные здания, белые дороги в застройке и оранжевые вне неё; монохромные знаки с обводкой рендерера.</td>
<td width="50%" valign="top"><a href="docs/showcase/gallery/osm-overview-z15.webp"><img src="docs/showcase/gallery/osm-overview-z15.webp" alt="Городской контраст — Монако с высоты · Z15" width="100%"></a><br><strong>Городской контраст</strong><br>Контрастная транспортная и городская карта.</td>
</tr>
<tr>
<td width="50%" valign="top"><a href="docs/showcase/gallery/usgs-civil-z15.webp"><img src="docs/showcase/gallery/usgs-civil-z15.webp" alt="USGS-inspired — Монако с высоты · Z15" width="100%"></a><br><strong>USGS-inspired</strong><br>Сдержанная природно-топографическая палитра.</td>
<td width="50%" valign="top"><a href="docs/showcase/gallery/european-topo-z15.webp"><img src="docs/showcase/gallery/european-topo-z15.webp" alt="Европейский — Монако с высоты · Z15" width="100%"></a><br><strong>Европейский</strong><br>Мягкие оттенки ландшафта и читаемая застройка.</td>
</tr>
</table>

#### Порт Эркюль · Z17

Гавань, кварталы, транспорт и горизонтали.

<table>
<tr>
<td width="50%" valign="top"><a href="docs/showcase/gallery/russian-topo-z17.webp"><img src="docs/showcase/gallery/russian-topo-z17.webp" alt="Русская топография — Порт Эркюль · Z17" width="100%"></a><br><strong>Русская топография</strong></td>
<td width="50%" valign="top"><a href="docs/showcase/gallery/osm-overview-z17.webp"><img src="docs/showcase/gallery/osm-overview-z17.webp" alt="Городской контраст — Порт Эркюль · Z17" width="100%"></a><br><strong>Городской контраст</strong></td>
</tr>
<tr>
<td width="50%" valign="top"><a href="docs/showcase/gallery/usgs-civil-z17.webp"><img src="docs/showcase/gallery/usgs-civil-z17.webp" alt="USGS-inspired — Порт Эркюль · Z17" width="100%"></a><br><strong>USGS-inspired</strong></td>
<td width="50%" valign="top"><a href="docs/showcase/gallery/european-topo-z17.webp"><img src="docs/showcase/gallery/european-topo-z17.webp" alt="Европейский — Порт Эркюль · Z17" width="100%"></a><br><strong>Европейский</strong></td>
</tr>
</table>

#### Монте-Карло · Z19

Детализация улиц, малых объектов, входов и деревьев.

<table>
<tr>
<td width="50%" valign="top"><a href="docs/showcase/gallery/russian-topo-z19.webp"><img src="docs/showcase/gallery/russian-topo-z19.webp" alt="Русская топография — Монте-Карло · Z19" width="100%"></a><br><strong>Русская топография</strong></td>
<td width="50%" valign="top"><a href="docs/showcase/gallery/osm-overview-z19.webp"><img src="docs/showcase/gallery/osm-overview-z19.webp" alt="Городской контраст — Монте-Карло · Z19" width="100%"></a><br><strong>Городской контраст</strong></td>
</tr>
<tr>
<td width="50%" valign="top"><a href="docs/showcase/gallery/usgs-civil-z19.webp"><img src="docs/showcase/gallery/usgs-civil-z19.webp" alt="USGS-inspired — Монте-Карло · Z19" width="100%"></a><br><strong>USGS-inspired</strong></td>
<td width="50%" valign="top"><a href="docs/showcase/gallery/european-topo-z19.webp"><img src="docs/showcase/gallery/european-topo-z19.webp" alt="Европейский — Монте-Карло · Z19" width="100%"></a><br><strong>Европейский</strong></td>
</tr>
</table>

Все четыре оформления автоматически доступны в списке проектов примера PostGIS. Режим единого рендера включён по умолчанию: один итоговый PNG на тайл с общей раскладкой знаков и надписей.

#### Детализация Z20

Один исходный XYZ-фрагмент для четырёх пресетов без растровой отмывки. Отдельно проверены все 80 сочетаний стиля и зума 1–20 на закреплённой выгрузке Монако.

| Русская топография | Городской контраст | USGS-inspired | Европейский |
| :---: | :---: | :---: | :---: |
| [![Русская топография](docs/showcase/preset-russian-topo-z20.webp)](docs/showcase/preset-russian-topo-z20.webp) | [![Городской контраст](docs/showcase/preset-osm-overview-z20.webp)](docs/showcase/preset-osm-overview-z20.webp) | [![USGS-inspired](docs/showcase/preset-usgs-civil-z20.webp)](docs/showcase/preset-usgs-civil-z20.webp) | [![Европейский](docs/showcase/preset-european-topo-z20.webp)](docs/showcase/preset-european-topo-z20.webp) |

### Как устроен теневой рельеф

Одна область и одна DSM. Последовательное включение слоёв от цвета высот до горизонталей демонстрирует их работу в собственном рендерере. Сечение — 20 м; утолщённые линии — через 100 м.

<table><tr>
<td width="33%" valign="top"><a href="docs/showcase/gallery/terrain-color.webp"><img src="docs/showcase/gallery/terrain-color.webp" alt="Цветная модель высот" width="100%"></a><br><strong>Цвет высот</strong></td>
<td width="33%" valign="top"><a href="docs/showcase/gallery/terrain-shade.webp"><img src="docs/showcase/gallery/terrain-shade.webp" alt="Цветная модель с теневой отмывкой" width="100%"></a><br><strong>Цвет + прозрачная отмывка</strong></td>
<td width="33%" valign="top"><a href="docs/showcase/gallery/terrain-contours.webp"><img src="docs/showcase/gallery/terrain-contours.webp" alt="Цветная модель с отмывкой, изолиниями и высотными отметками" width="100%"></a><br><strong>Отмывка + горизонтали</strong></td>
</tr></table>

[Воспроизвести расширенную галерею](examples/osm-postgis/README.md#расширенная-галерея-четырёх-стилей) · [Правила масштабной генерализации](docs/SCALE_CARTOGRAPHY.md).

## Видеодемонстрация

<p align="center"><a href="docs/showcase/showcase.mp4"><img src="docs/showcase/demo.gif" width="640" alt="Анимированная демонстрация: цветная модель высот, отмывка, обзорная карта, городская детализация"></a></p>

[Открыть MP4 (9,4 секунды)](docs/showcase/showcase.mp4) · [Скачать исходный ролик](https://raw.githubusercontent.com/uia-zyx/map-tile-render-gpu/main/docs/showcase/showcase.mp4) · [Воспроизвести пример](examples/osm-postgis/README.md#автономный-топографический-пример-без-postgis)

<details>
<summary>Источники карт и ограничения</summary>

© [OpenStreetMap contributors](https://www.openstreetmap.org/copyright), ODbL 1.0; Geofabrik 2026-12-22. Produced using Copernicus WorldDEM-30 © DLR e.V. 2010–2014 and © Airbus Defence and Space GmbH 2014–2018 provided under COPERNICUS by the European Union and ESA; all rights reserved. The organisations in charge of the Copernicus programme by law or by delegation do not incur any liability for any use of the Copernicus WorldDEM-30.

Карты демонстрируют оригинальный гражданский стиль по мотивам советских условных знаков 1983 года. Это не официальные топографические листы; DSM имеет исходный шаг около 30 м. [Источники и воспроизведение](examples/osm-postgis/README.md).

</details>

## Возможности

- **Картография:** [бесшовная дорожная сеть и редактор линий](docs/ROAD_NETWORK_AND_EDITOR.md), [иерархия z1–20 и дороги по OSM-тегам](docs/SCALE_CARTOGRAPHY.md), масштабные пороги, приоритеты подписей, агрегация зданий, оригинальные SVG-символы, штриховка и составные линии.
- **Рельеф:** GeoTIFF/COG, прозрачная отмывка, цветные высоты, производные горизонтали и высотные отметки.
- **Данные:** GeoJSON, GDAL/OGR и PostGIS с пространственными запросами и типизированными фильтрами.
- **AI:** [GIS Agent SDK](docs/GIS_AGENT.md) — выбор разрешённых моделей, большой контекст, цикл read-only инструментов и результаты в чате.
- **Управление:** React/TypeScript-студия, постоянные проекты, редактируемые стили, легенды, экспорт XYZ.
- **Интеграции:** HTTP API, TileJSON, XYZ PNG, WMS 1.1.1/1.3.0 ограниченного профиля.

## Запуск

```sh
docker compose up --build
# http://localhost:8080/ — студия
# http://localhost:8080/studio — альтернативный адрес студии
```

Корневой `compose.yml` обслуживает Rust API и React + TypeScript + OpenLayers. По умолчанию слушает localhost:8080, `MAP_PORT` меняет порт. `MAP_RENDERER=auto` выбирает доступный аппаратный GPU; при отсутствии или только программном GPU-адаптере выбирает независимый CPU. Для CPU явно: `MAP_RENDERER=cpu docker compose up --build`.

### Один Compose и автоматический выбор GPU

Требуется Docker Compose 2.24.4+ и Python 3.10+ на машине запуска.
Вместо выбора override вручную запустите **одну команду из корня проекта**:

Linux / WSL2:

```sh
python3 tools/start_renderer.py
# Для реального примера Monaco (отдельный PostGIS):
python3 tools/start_renderer.py --example
```

Windows PowerShell:

```powershell
py -3 tools/start_renderer.py
py -3 tools/start_renderer.py --example
```

Launcher работает с **одним соответствующим compose.yml**, собирает образ
renderer один раз, проверяет фактические GPU-адаптеры внутри одноразового
контейнера без запуска БД/HTTP, выбирает прошедший строгий WGPU probe
NVIDIA/Vulkan/OpenGL или AMD/Intel DRM, и запускает только выбранный сервис.
Отсутствие подходящего аппаратного GPU в автоматическом режиме явно
сообщается и выбирается независимый CPU renderer. Никакая строка имени
адаптера не заменяет проверку `hardware_confirmed` / PCI vendor.

```sh
# Только аппаратный GPU: при отказе текущий renderer остаётся работать.
python3 tools/start_renderer.py --require-gpu
# Явно выбрать NVIDIA (никакого CPU fallback) или CPU:
python3 tools/start_renderer.py --mode nvidia
python3 tools/start_renderer.py --mode cpu
# Только диагностика, не запускает и не останавливает renderer:
python3 tools/start_renderer.py --probe-only
# Остановить renderer этого проекта, PostGIS/volumes оставить:
python3 tools/start_renderer.py --stop
```

`--example` можно совмещать с любым из этих параметров. Если в .env
уже установлен `MAP_REQUIRE_HARDWARE_GPU=1`, автоматический режим
сохраняет строгость. В `--mode auto` настройки `MAP_RENDERER=cpu`/`gpu`,
`MAP_GPU_VENDOR` и `MAP_GPU_BACKEND` сохраняются: CPU отключает probe,
`gpu` запрещает CPU fallback, а явно заданные vendor/backend ограничивают
выбор проверяемого адаптера. При отсутствии подходящего GPU и
`MAP_RENDERER=auto` без строгого требования launcher явно выбирает CPU.
Явный `--mode cpu` — отдельный сознательный выбор; `--mode nvidia` /
`amd` / `intel` заменяет vendor/renderer, но сохраняет заданный backend.
`--mode wslg-gl` явно выбирает GL. Конфликт CPU и `--require-gpu` отклоняется.
AMD/Intel DRM можно указать в native Linux или удалённом Docker daemon
через `--mode amd` / `--mode intel`, `--drm-device /dev/dri/renderD128
--render-gid <gid>` (явно выбранный node не переключится молча на CPU).
WSLg OpenGL с пробросом локального X11 socket — только opt-in, из WSL
Linux shell: `--allow-wslg` или `--mode wslg-gl`. Этот профиль всё равно
откажет при неизвестной идентичности GPU. CUDA не является selectable
backend, пока не проверен на реальной видеокарте.

Compose сам по себе не может добавить устройства контейнеру после
обнаружения GPU внутри него: поэтому аппаратный выбор делает короткий
host launcher. Профили `renderer-cpu`, `renderer-nvidia`,
`renderer-drm`, `renderer-wslg` не активируются по умолчанию.
Обычный `docker compose up --build` без launcher по-прежнему запускает
исходный `renderer`, безопасный без GPU. Не используйте
`docker compose --profile '*' up` (все профили имеют один HTTP-порт);
если нужен ручной режим, явно указывайте один сервис, например
`docker compose build renderer && docker compose up -d --no-build renderer-nvidia`.

При переключении launcher останавливает только renderer **того же
Compose проекта**, после успешной диагностики нового GPU (или явного
CPU выбора), и ждёт готовности выбранного сервиса. Не выполняется down,
rm или удаление томов; PostGIS и сохранённые проекты остаются.
При сбое переключения предпринимается запуск предыдущего остановленного
контейнера без пересоздания; обновление того же сервиса может пересоздать
его обычным Compose способом, сохраняя volumes. Используйте
`--project-name <name>`, если проект ранее запускался с -p.
Старые перечисленные ниже override-файлы оставлены совместимыми.

[Как Compose активирует явно выбранный профиль](https://docs.docker.com/compose/how-tos/profiles/).

### Аппаратный GPU в Docker

Требуется Docker Compose 2.24.4+ и рабочий драйвер на хосте. GPU-профили не запускают импорт данных на GPU и не требуют CUDA/ROCm: рендерер использует wgpu (Vulkan).

**NVIDIA** (Linux, NVIDIA Container Toolkit, выбрать индекс GPU или UUID):

```sh
docker compose -f compose.yml -f compose.gpu.nvidia.yml up -d --build
# MAP_NVIDIA_DEVICE=1 — другая карта
```

**AMD / Intel** (нативный Linux, Mesa RADV/ANV, выбрать существующий render node):

```sh
export MAP_DRM_DEVICE=/dev/dri/renderD128
export RENDER_GROUP_ID=$(stat -c '%g' "$MAP_DRM_DEVICE")
export MAP_GPU_VENDOR=amd # intel или any
docker compose -f compose.yml -f compose.gpu.amd-intel.yml up -d --build
```

Проверить: `curl -fsS http://127.0.0.1:8080/healthz` — `backend: gpu`, `software: false`, имя адаптера, `hardware_confirmed: true`. GPU-overrides отключают автоматический CPU fallback: при недоступном аппаратном адаптере сервер завершится с диагностикой. Базовый Compose с CPU продолжает работать без GPU. Используется только выбранное устройство, без privileged и проброса всего /dev. `MAP_GPU_BACKEND=gl` можно задать при наличии подходящего OpenGL-драйвера.

Docker Desktop / Windows / WSL2: GPU-поддержка Docker Desktop ориентирована на NVIDIA GPU-PV; наличие CUDA не гарантирует доступность Vulkan в Linux-контейнере. AMD/Intel DRM-профиль рассчитан на нативный Linux. Физические GPU и Docker runtime необходимо проверить на целевом хосте. Документация: [Docker GPU](https://docs.docker.com/compose/how-tos/gpu-support/), [NVIDIA Toolkit](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/docker-specialized.html), [Docker Desktop GPU](https://docs.docker.com/desktop/features/gpu/).

Диагностика **без запуска БД/HTTP-сервера**, с теми же разрешениями и UID
(для AMD/Intel замените файл override и задайте `RENDER_GROUP_ID`):

```sh
docker compose -f compose.yml -f compose.gpu.nvidia.yml build renderer
docker compose -f compose.yml -f compose.gpu.nvidia.yml run --rm --no-deps renderer --gpu-info
docker compose -f compose.yml -f compose.gpu.nvidia.yml run --rm --no-deps renderer --vulkan-info
```

Для примера Monaco используйте пути к обоим файлам из `examples/osm-postgis/`.
`--gpu-info` показывает фактически перечисленные WGPU адаптеры (PCI vendor/device,
backend, тип, driver, признак программного GPU), пробует создание устройства и
pipeline именно с запрошенными ограничениями и возвращает ошибку, если ни
один допустимый адаптер не инициализировался. Успешный `nvidia-smi` сам по себе
проверяет только compute/utility, а не Vulkan. Сопоставьте его с `--vulkan-info`
и сообщением `--gpu-info`. В WSL2 наличие `/dev/dxg` не гарантирует
аппаратного Vulkan; образ не может установить отсутствующий графический драйвер
хоста. Для NVIDIA может потребоваться запуск на нативном Linux с NVIDIA
Container Toolkit и графическим ICD. Сервер не отключает строгий режим ради
запуска и не выдаёт llvmpipe/SwiftShader за физический GPU.

`XDG_RUNTIME_DIR` автоматически создаётся с правами 0700 и владельцем
текущего UID внутри контейнера; безопасный пользовательский каталог сохраняется.
Не назначайте общий `/tmp` runtime-каталогом. Логи показывают видимые
`/dev/dri/renderD*`, NVIDIA device, признаки WSL2 и доступные Vulkan ICD.
Пользовательские `VK_DRIVER_FILES`, `VK_ICD_FILENAMES`,
`VK_ADD_DRIVER_FILES` не перезаписываются: наличие манифеста ещё не означает
наличие драйвера или физического GPU. Устаревший/неверный override может сам
скрывать нужный адаптер. При строгом режиме WGPU-адаптер типа Other (неизвестное
устройство, часто встречается с GL) не признаётся аппаратным; предпочтителен
Vulkan, который сообщает тип адаптера. Для Windows/WSL2, где Vulkan не видит NVIDIA, добавлен экспериментальный
[WSLg OpenGL probe/profile и варианты DX12/CUDA](docs/windows-gpu.md).
Он сохраняет строгую проверку адаптера, а не подменяет неизвестный PCI vendor. Дополнительные справки: [правила объединения Compose](https://docs.docker.com/reference/compose-file/merge/), [порядок поиска драйверов Vulkan](https://github.com/KhronosGroup/Vulkan-Loader/blob/main/docs/LoaderDriverInterface.md).


Каталог `./projects` сохраняется на хосте и доступен в контейнере как `/app/projects`. Храните там проект, JSON стилей и данные/изображения; файлы игнорируются Git. Для Linux с нестандартным UID/GID указывайте `MAP_UID=$(id -u) MAP_GID=$(id -g)`; Compose не меняет владельца или права существующих файлов. Активный конфиг: `MAP_CONFIG=/app/projects/my-map/config.json`. Секреты остаются в env, не в JSON. Произвольные объявленные в конфиге `dsn_env` можно задавать в локальном `.env`, который передаётся только в контейнер; храните в нём только необходимые этому сервису переменные.

Из исходников: Node.js 22+, `npm ci --prefix web && npm run build --prefix web`, Rust 1.89+, `cargo run --locked --release`. Rust автоматически обслуживает `web/dist`, либо путь из `MAP_WEB_DIST`. Только для локальных Rust-тестов без frontend build доступен встроенный legacy UI, при использовании векторных/растровых GDAL источников также установите `gdal-bin`. `MAP_CONFIG=/path/config.json`, `MAP_BIND=127.0.0.1:8080`, `MAP_RENDERER=auto|gpu|cpu`, `MAP_GPU_BACKEND=auto|vulkan|gl`. Нативный сервер по умолчанию слушает loopback; Docker публикует по умолчанию только локальный порт. HTTP Host по умолчанию ограничен `localhost`, `127.0.0.1`, `[::1]`. Для частного LAN или аутентифицированного reverse proxy явно настройте `MAP_ALLOWED_HOSTS` (и `MAP_ALLOWED_ORIGINS` для HTTPS). Не используйте открытый публичный сервер с недоверенным конфигом. Это защита от DNS rebinding/CSRF, а не аутентификация; настройте TLS, аутентификацию и лимиты на reverse proxy. [Подробнее](docs/request-security.md).

## Реализовано

[Реальный пример Monaco с PostGIS, локальным OSM PBF и рельефом Copernicus](examples/osm-postgis/README.md): отдельный example Compose, импорт только в пустую БД, цветной рельеф, горизонтали и отметки DSM.

[Постоянное хранилище проектов и стилей](docs/PROJECT_STORAGE.md): один root Compose монтирует `projects`; черновики и стили сохраняются отдельно от активной конфигурации, без скрытой активации.

[Общая раскладка подписей между слоями: XYZ/WMS/ZIP](docs/SHARED_COMPOSITION.md). [Генерализация](docs/GENERALIZATION.md), [условные пространственные маски](docs/SPATIAL_MASKS.md), [масштабная агрегация зданий](docs/BUILDING_AGGREGATION.md), [редактор узоров SVG/PNG/JPEG](docs/PATTERN_SYMBOLS.md), [библиотека шрифтов](docs/label-fonts.md), [инструменты DEM](docs/terrain.md), [4 гражданских пресета Монако](examples/osm-postgis/presets/README.md).

- XYZ PNG 256×256, EPSG:3857, z0–22, координаты XYZ от верхнего левого угла. Основной режим студии — один серверный PNG на XYZ со всеми видимыми векторными, растровыми и hillshade слоями (до 128 настроенных слоёв через POST, без автоматического перехода на раздельные запросы). Черновая непрозрачность и стили доступны без сохранения. Отдельный многослойный режим — JSON MapLibre с растровыми XYZ и опциональными настоящими MVT для совместимых геометрических слоёв (`MAP_MVT_ENABLE=1`). Отдельный режим «Вектор MVT + PNG / JSON» действительно декодирует совместимые PBF в браузере (OpenLayers Canvas), оставляет растры и сложные стили серверными PNG. Основной режим и черновики остаются единым серверным PNG. [Профиль MVT, API и ограничения](docs/MVT_GEOMETRY.md). WMS/ZIP: сохранённая композиция до 32 слоёв.
- GeoJSON (RFC 7946): точки, линии, полигоны с отверстиями, multi-геометрии и коллекции. CPU подготавливает геометрию, пространственный R-tree отбирает пересекающиеся объекты; wgpu рисует пространственно отобранную геометрию на offscreen текстуре с 4x MSAA. CPU растеризатор выполняет тот же набор треугольников, четыре субпиксельных сэмпла и прозрачное наложение.
- Vulkan/OpenGL backend выбирается настройкой wgpu; RGB+alpha PNG с корректным straight alpha.
- Локальные векторные форматы GDAL/OGR, например GPKG/SHP, перепроецируются в WGS84; PostGIS пространственный запрос по bbox с ограничением размера, источник задаётся в конфиге. PostGIS NoTLS только внутри доверенной закрытой сети; логин/пароль в переменной среды.
- Растры GeoTIFF/COG и поддерживаемые GDAL форматы, GDAL warp в EPSG:3857, PNG; hillshade из DEM. Это GDAL CPU обработка, не GPU raster warp.
- Редактор стиля: fill/stroke/point RGBA, толщина/радиус в пикселях, прозрачность, локальные шаблоны, порядок и видимость слоёв. Серверное конфигурирование через JSON; черновые изменения просмотра не меняют активную карту до явного сохранения проекта.
- Упрощение линий (0.5 px), агрегация лишь явно помеченных `building` маленьких полигонов (до 2.5 px) по глобально выровненной 4 px сетке на z≤13; одиночные здания сохраняются. Это ограниченная эвристика, не топологически полная генерализация.
- Стилизованный демонстрационный набор данных (не реальные геоданные), топографическая цветовая палитра и условный рельеф. Вдохновлён советскими картографическими принципами, не сертифицированный топографический лист. См. [ГКИНП 05-029-84 §44/48](https://files.stroyinf.ru/Data2/1/4293849/4293849307.htm) и [условные знаки 1983 г.](https://eztf.lu.lv/fileadmin/user_upload/lu_portal/projekti/gzzf/Kartes/Apzimejumi_un_informacija/symbols_25k.pdf).
- WMS 1.1.1/1.3.0 ограниченного профиля: GetCapabilities, GetMap, одна область и один PNG. Обычный EPSG:3857 до 2048×2048 и 128 операций layer×tile; расширенный WMS (проверяйте GET /wms/capabilities) до 10000×10000 с отдельными ограничениями тайлов, операций и времени. GET /wms/projections перечисляет фактически доступные CRS; POST /wms/plan проверяет зону и возвращает точные проецированные границы/порядок осей для выбранной версии WMS. Большой запрос не снижает расчётную детализацию автоматически. Не заявляется полный стандарт OGC: [WMS](https://www.ogc.org/standards/wms/). Лимит ZIP по группам слоёв — отдельный.
- Кеш обычных PNG тайлов: корневая карта до 256 записей/64 МиБ, каждый снимок активного проекта до 128 записей/16 МиБ, все проектные снимки вместе до 64 МиБ буферов (включая вытесненные снимки, ещё обслуживающие запросы). TTL 30 секунд; пользовательские варианты стиля не кешируются сервером, чтобы не вытеснять обычные тайлы. [Измерения LRU](docs/performance-cache.md). До восьми параллельных задач; остальным HTTP 503 (повторить). Невалидные координаты/стили возвращают 400.

- Временный предпросмотр отмывки зарегистрированной ЦМР на карте (многослойный режим): прозрачные тени и блики, геопривязка EPSG:3857, регулировка интенсивности, переход к области и удаление. Скачивание GeoTIFF остаётся отдельным действием; предпросмотр не изменяет опубликованные тайлы. [Документация](docs/terrain.md).

## API

[Каталог PostGIS и типизированные фильтры](docs/postgis-catalog.md), [Подписи, изолинии и штриховые линии](docs/LABELS.md), [Гражданские условные знаки, обводки и штриховка](docs/CIVIL_SYMBOLS.md). Подписи и сложные PNG/SVG-знаки компонуются CPU-растеризатором, векторная геометрия может использовать GPU. Доступны разрешённые семейства DejaVu/Liberation и установленные опциональные Noto, без произвольных путей шрифтов.

Студия: http://localhost:8080/ или http://localhost:8080/studio. Презентация размещена на GitHub в этом README. Веб-документация: http://localhost:8080/docs. Кнопка «Гид» в студии открывает пошаговые инструкции по проектам, данным, слоям, стилям, SVG, рельефу и экспорту; поиск по задачам ведёт к настоящим инструментам, не меняя настройки автоматически. На странице `/docs` доступны быстрые ссылки обратно в студию (с сохранением выбранного проекта) и технический справочник. [Автономная топография Монако (без PostGIS)](examples/osm-postgis/README.md#автономный-топографический-пример-без-postgis) · [API, TileJSON и сравнение серверов](docs/tile-server-comparison.md). [Потоковый экспорт XYZ в ZIP](docs/xyz-export.md) поддерживает до 4096 layer×tile с manifest.json и частичными результатами.

```sh
curl http://localhost:8080/healthz
curl http://localhost:8080/layers
curl 'http://localhost:8080/tiles/buildings/14/9903/5122.png?renderer=cpu' -o tile.png
curl 'http://localhost:8080/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetCapabilities'
curl 'http://localhost:8080/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&SRS=EPSG:3857&BBOX=4182000,7497000,4190000,7503000&WIDTH=512&HEIGHT=512&LAYERS=forest,roads,buildings&STYLES=&FORMAT=image/png&TRANSPARENT=TRUE' -o map.png
```

`GET /tiles/{layer}/{z}/{x}/{y}.png?renderer=auto|gpu|cpu` — пер-тайловый рендерер. `style` параметр принимает URL encoded JSON, например `{"fill":[0.4,0.6,0.2,0.8],"stroke":[0.1,0.2,0.1,1],"width":2,"radius":4,"generalize":true}`. Цвета 0..1, ширина/радиус 0..64.

## Источники и конфигурация

См. `config.json`. Для настраиваемой отмывки рельефа: [параметры Hillshade](docs/HILLSHADE.md). Локальные векторные слои в /layers содержат фактический тип геометрии, число записей с геометрией и количество геометрических частей. Для PostGIS тип доступен при запросе метаданных таблицы, общее количество не вычисляется дорогостоящим COUNT. Каждый слой имеет id, title, kind (geojson/vector/postgis/raster/hillshade), path или dsn_env/table/geometry_column, диапазон zoom, opacity, visible, style. Пути относительно файла конфигурации. Для собственных данных смонтируйте каталог с конфигом и данными read-only и задайте MAP_CONFIG. Пример PostGIS слоя:
```json
{"id":"buildings","title":"Buildings","kind":"postgis","dsn_env":"MAP_DB_DSN","table":"public.buildings","geometry_column":"geom"}
```
Настройте GiST индекс на геометрии, единый валидный SRID, роль только SELECT, таймауты запросов. Пример не содержит действующих данных или credentials.

## Ограничения и план развития

[Сравнительный аудит и программа развития](docs/competitive-audit.md) — датированный срез текущего профиля и сопоставление с MapServer, QGIS, GeoServer, MapLibre и другими системами; приоритеты, критерии проверки и ограничения. Это план, а не утверждение о полной совместимости.

- MVT/PBF выдаётся по опциональному geometry-only профилю; отсутствуют атрибуты/ID и расширенная стилизация MVT. Нет WMTS, WFS, GetFeatureInfo, SLD, QGIS/MapServer mapfile, внешних WMS/XYZ адаптеров, растровой GPU перепроекции, полного каталога сложных условных знаков, полноценного topology-aware dissolve/union, редактирования геометрии/трансформаций; WMS ограничен зарегистрированными проекциями и одной зоной на запрос. GeoJSON через антимеридиан должен быть предварительно разбит согласно RFC 7946.
- Набор слоёв сейчас ограничен 128; локальный вектор загружается в память, PostGIS отбирается per tile. Миллионы объектов требуют MVT/пространственного SQL persistence, сегментированных индексов, кэшей и load testing; миллионы слоёв требуют каталога/пагинации, а не одного JSON. Не заявляется промышленная масштабируемость.
- Следующие этапы: более развитые типизированные правила/map styles (поклассовые symbolizers, fallback и легенды; группы, zoom и типизированные фильтры уже доступны в активных проектах), расширенная типографика и сложные карты условных знаков, истинная картографическая генерализация и пространства с различными CRS; WMS/XYZ серверные sources, тайловый экспорт больших областей через bounded очередь; GPU compute для растра и геометрии, reusable GPU batch buffers, профилирование.
- OpenAI-compatible style generator реализован как выключенная по умолчанию опция (см. ниже). MCP интеграция остаётся следующим этапом; внешний провайдер не вызывается без явной настройки и запроса оператора.
- Физический Vulkan GPU, NVIDIA, реальная PostGIS production БД, Docker runtime необходимо отдельно проверять на целевом хосте. См. CI.

## Проверки

Расширенный редактор условных знаков: составные линии (casing + inner stroke), штриховка полигонов (глобальная фаза между XYZ, отверстия), четыре формы точечных знаков с привязкой center/bottom, перевод мм в пиксели. `MAP_CONFIG=config.civil.example.json` (локально) или `MAP_CONFIG=/app/config.civil.example.json docker compose up --build` — оригинальный демонстрационный пресет, вдохновлённый топографической картографией; не полная реализация официальных условных знаков 1983 года.

В подтверждённом прогоне листов пройдены 84 frontend-теста, реальный браузер Chromium с оригинальным PNG и DPI, а отдельный региональный прогон сформировал реальные листы Тулы, включая 10000 × 10000. [CI интерфейса](https://github.com/uia-zyx/map-tile-render-gpu/actions/runs/51757711872), [региональный CI](https://github.com/uia-zyx/map-tile-render-gpu/actions/runs/51757624594). Тестовая инфраструктура включает сборку и запуск корневого Compose, реальный пример Monaco с PostGIS и повторным импортом, типизированный PostGIS-фильтр на тестовой БД, программные backend Vulkan/OpenGL, HTTP XYZ/WMS/ZIP, проекты, символы, DEM и локальный mock AI/PDF. GPU здесь не физический. Для дополнительной PostGIS integration используйте отдельную тестовую БД и MAP_TILE_TEST_POSTGIS_DSN (без секретов в репозитории).


```sh
cargo test --locked
MAP_TEST_GPU=1 cargo test --locked --test render -- --nocapture
MAP_RENDERER=cpu cargo run --locked
python tests/http_smoke.py http://localhost:8080
```

Дополнительный браузерный тест реального React/Rust entrypoint: после сборки frontend и Rust установите Playwright + Chromium и запустите `python web/tests/real_backend_smoke.py` (или задайте `MAP_CHROMIUM` на свой браузер). Скрипт запускает отдельный локальный сервер, проверяет реальные PNG и наборы контролов для геометрии, сохраняет скриншоты.

## Опциональный ИИ-редактор стиля

В стандартный Docker-образ включена поддержка AI-провайдера; при пустых настройках AI выключен. Для включения заполните локальный игнорируемый `.env` (включая модель и ключ). Один и тот же `docker compose up --build`; дополнительных Compose нет. `MAP_AI_ENABLE=auto` включает endpoint лишь при валидных настройках, `0` принудительно выключает, `1` явно включает. Никаких запросов к провайдеру при старте. Используйте приватную сеть/аутентифицированный reverse proxy.

```sh
cp .env.example .env
# MAP_AI_BASE_URL, MAP_AI_MODEL, MAP_AI_API_KEY заполнить локально
docker compose up --build
# Из исходников требуется cargo run --locked --features ai-provider
```

Переменные окружения сервера (секреты не помещать в config.json и Git):

| Переменная | Значение |
|---|---|
| `MAP_AI_ENABLE` | `auto` — при валидной полной конфигурации, `1` — явно включить, `0` — выключить |
| `MAP_AI_BASE_URL` | базовый URL API, например `https://api.openai.com/v1` (без query, userinfo, fragment) |
| `MAP_AI_MODEL` | модель, разрешённая конфигурацией конкретного провайдера |
| `MAP_AI_API_KEY` | ключ только на сервере; рекомендуется локальный игнорируемый `.env` или менеджер секретов |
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

## Следующие этапы и ограничения

- Четыре оригинальных гражданских пресета на одной географии Монако
  доступны как редактируемые активные проекты. При создании проекта из
  совместимого пресета в его собственное хранилище устанавливаются 84
  оригинальных SVG-ресурсов в нормализованном PNG-виде (заливки и точечные
  знаки). Проектный выбор символов уже работает; автоматический подбор
  отдельного символа для каждого объекта по атрибуту в одном слое остаётся
  следующим этапом (сейчас доступны отдельные слои с типизированным фильтром).
  Это стили, вдохновлённые картографией, не точное воспроизведение всех
  официальных условных знаков или сертифицированных масштабов.
- Векторная генерализация и агрегация зданий имеют явные масштабные пороги.
  Коллизии меток и символов согласованы между XYZ тайлами отдельного слоя.
  Явный режим [общей раскладки](docs/SHARED_COMPOSITION.md) для 1–32 источников
  (не более 16 непустых слоёв знаков/надписей на тайл) поддерживает единые приоритеты, буфер и XYZ/WMS/ZIP; независимые PNG-слои
  без этого режима не обмениваются размещением. Контуры агрегированных
  зданий не являются геодезически точными границами кварталов.
- GPU-атлас символов, серверные внешние WMS/XYZ-источники, развитая
  топологическая генерализация, растровая GPU-перепроекция и большинство
  протоколов OGC пока не реализованы. Сложные символы, подписи и заливки
  компонуются CPU даже с GPU-геометрией.
- AI работает только при явной конфигурации провайдера и запросе пользователя.
  Локальное PDF-превью извлекает ограниченный текст и изображения страниц;
  внешняя передача текста и изображений требует независимого явного согласия
  на каждый запрос, для изображений также серверный `MAP_AI_PDF_VISION=1`
  и совместимая vision-модель. См. [PDF vision](docs/pdf-vision.md).
  Модель не выполняет MCP/SQL/команды и не активирует проект автоматически.
- Печатная компоновка и расширенный MVT (атрибуты/ID, сложные векторные подписи/символы) отложены. Тестирование промышленной нагрузки,
  физического GPU и больших баз на целевом оборудовании необходимо отдельно.

## Активные проекты: отдельные адреса и стили
При включенном `MAP_PROJECTS_DIR` в студии доступен список активных проектов.
Создайте проект с отдельным slug и независимой копией настроек серверной карты:
```sh
curl -X POST http://localhost:8080/api/projects/monaco-style \
  -H 'Content-Type: application/json' \
  -d '{"title":"Монако — мой стиль","clone_configured":true}'
curl http://localhost:8080/api/projects/monaco-style/layers
curl 'http://localhost:8080/api/projects/monaco-style/wms?SERVICE=WMS&REQUEST=GetCapabilities'
```
Для конфигурации примера Monaco список пресетов доступен в `GET /api/projects`.
Создание оригинального гражданского топографического проекта с совместимыми источниками:
```sh
curl -X POST http://localhost:8081/api/projects/monaco-topo \
  -H 'Content-Type: application/json' \
  -d '{"title":"Монако — топография","preset":"russian-topo"}'
curl http://localhost:8081/api/projects/monaco-topo/builtin-symbols
```
Другие значения: `osm-overview`, `usgs-civil`, `european-topo`. Эти пресеты
требуют совместимых алиасов источников и области; в обычной демонстрационной
конфигурации они не предлагаются.

В React выберите проект и настройте стили, видимость и прозрачность; кнопка
«Сохранить настройки проекта» активирует изменения для всех его XYZ/WMS/ZIP
запросов. Старые не проектные маршруты остаются картой оператора. Ссылку на выбор проекта можно открыть как `/?project=monaco-style`. Настройки шаблонов браузера разделены по проектам.
`GET /api/projects/{slug}` возвращает активный документ; `PUT` с его
полем `active` (в качестве самого тела запроса) атомарно заменяет документ.
После перезапуска он восстанавливается из `active.json` в директории проекта.
Отдельные маршруты `/projects/{slug}/draft` (или `/api/projects/{slug}/draft`) — это **неактивные черновики**,
их сохранение не влияет на отрисовку.

Источники активного проекта: `{"kind":"configured","id":"alias","layer_id":"roads"}`
(только разрешённая оператором конфигурация), `catalog` с известными
`source_id`/`table_id` (только типизированные фильтры) или локальный
`asset` с путём `data/example.geojson` или `images/example.tif` в собственном `assets` проекта.
В редакторе «Источники и группы» доступна [библиотека загружаемых данных](docs/PROJECT_DATASETS.md): GeoJSON WGS84 и геопривязанные 8-битные GeoTIFF, один источник для многих слоёв.
Добавление фильтров к локальным файлам или legacy PostGIS без каталога
пока явно отклоняется. Группы наследуют фильтры в каталожных источниках.
Подключения SQL, DSN, произвольные пути и внешние URL через проектный API
не принимаются. Сервис предназначен для доверенного локального оператора,
а не для размещения независимых арендаторов с разграничением прав.
Проектные метаданные источников, файлы и шаблоны доступны через `/api/projects/{slug}/sources`, `/assets`, `/styles`. В окне структуры проекта можно добавлять разрешённые источники, группы и слои, менять порядок, настраивать [визуальные типизированные фильтры И/ИЛИ по каталогу](docs/VISUAL_QUERY.md). Свои PNG/JPEG/SVG загружаются в изолированное `/api/projects/{slug}/patterns`; ссылки на узоры и точечные изображения проверяются по выбранному проекту.
AI-предложения в активном проекте проверяют только его разрешённые имена слоёв через `/api/projects/{slug}/ai/chat` и `/ai/style/generate`; настройка ключа глобальная, ключ скрыт.
Данные операторских слоёв используются в неизменном виде, без копирования
в базу; GPU и лимиты задач общие, PNG-кэш изолирован на уровне проекта.

### ИИ-оформление всего проекта

Кнопка «ИИ» открывает общий модальный диалог проекта. Выберите серверную модель (или настройте провайдера при разрешённой локальной конфигурации), задайте общую картографическую тему, проверьте состав слоёв и подтвердите передачу данных. `/api/projects/{slug}/ai/project-style` возвращает только черновой пакет предложений: максимум 8 слоёв за вызов, целиком карта до 128 слоёв передаётся как контекст каждого пакета. Показывается количество внешних запросов; лимит контекста и стоимость зависят от провайдера. Сервис требует полное покрытие каждого пакета, проверяет версию карты и не применяет неполные ответы.

При `MAP_AI_AGENT=1` и явном согласии доступен обзор схемы уже привязанных PostGIS-источников: тип зарегистрированной геометрии, имена и типы до 32 скалярных столбцов, без строк, произвольного SQL, таблиц вне проекта и учетных данных. Недоступные схемы отмечаются. Для выборок разрешённых столбцов и SQL preview есть отдельный read-only GIS-агент. Предложения меняют шесть базовых параметров стиля и видимость/непрозрачность; растровые источники — только видимость и непрозрачность. Маски, условные знаки, подписи, фильтры, геометрия, источники и прочая структура не изменяются автоматически. После проверки можно применить все предложения локально или сохранить их одним существующим атомарным PUT проекта. В демонстрации доступен просмотр, не постоянное сохранение.
