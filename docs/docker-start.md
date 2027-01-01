# Запуск Docker, образы и хранение / Docker startup, images and storage

Готовый GitHub Release (пример версии): `python tools/start_renderer.py --release v1.2.3 --mode cpu`. Для готового региона добавьте `--example`. Команда загружает версионный образ без сборки. [Подробнее / release images](releases.md).

**Windows:** `start.cmd` (двойной щелчок). **Linux/WSL:** `./start.sh`.
В меню выберите основную карту или готовый регион, затем Auto/CPU/WGPU/CUDA.
Docker и Python 3.10+ должны быть установлены. Сервер открывается в браузере
после проверки готовности локального опубликованного адреса. Для удалённого
Docker откройте нужный адрес вручную. Импорт региона всегда отдельный:
`python tools/start_renderer.py --example --import-only`. Данные не удаляются.

| Режим | Тег по умолчанию | Переменная |
|---|---|---|
| CPU | `map-tile-render-gpu:cpu-local` | `MAP_CPU_IMAGE` |
| Авто и WGPU (NVIDIA, DRM, WSLg) | `map-tile-render-gpu:wgpu-local` | `MAP_WGPU_IMAGE` |
| CUDA | `map-tile-render-gpu:cuda-local` | `MAP_CUDA_IMAGE` |

Старый `MAP_RENDER_IMAGE` используется как резерв WGPU/авто, если
`MAP_WGPU_IMAGE` не задан. Не задавайте одинаковые теги. Launcher по умолчанию
повторно использует существующий выбранный образ; если отдельный стандартный
тег отсутствует, создаёт его из совместимого CPU/WGPU-образа (также проверяет
прежний `map-tile-render-gpu:local`). CUDA никогда не подменяется стандартным
образом. Обычный запуск собирает только отсутствующий образ; `--no-build`
(старый `--skip-build`) запрещает сборку, но допускает создание отсутствующего
совместимого локального тега. `--build --mode cpu|wgpu|cuda` обновляет явно
выбранное семейство. При Auto с CPU fallback существующий CPU-тег не заменяется.
Для ручного Compose: `docker compose build renderer-cpu`, затем
`docker compose up -d --no-build renderer-cpu`. Аналогично `renderer` (авто),
`renderer-cuda`; строгие WGPU-профили используют общий WGPU-тег. Не запускайте
несколько renderer одновременно; launcher останавливает только прежний.

## Хранение / storage

```text
store/                      root, or examples/store/
├── projects/               writable: project data, revisions, optional .tile-cache-v1
├── symbols/                writable: uploaded symbol library
├── cache/                  writable: optional raw vector parent-area cache, separate from PNG
├── style/                  read-only: configured styles
├── vector/                 read-only: configured vector files (regional PBF to importer)
├── raster/                 read-only: configured raster/DEM files
└── generations/            examples only: validated imported data, read-only to renderer
```

Региональный PostGIS использует отдельный именованный том `regional_database`;
он общий для двух жизненных циклов Compose. Импортёр пишет только своё
управляемое поколение. Скрипт `examples/scripts/renderer-entrypoint.sh` читает поколение
и задаёт конфигурацию. WSLg требует отдельные read-only системные монтирования.
Декларации общих монтирований используются повторно через YAML anchors; их
число, host paths, режимы чтения/записи и границы доступа сохранены. Один широкий
writeable bind ослабил бы изоляцию. Отдельного именованного тома для тайлов нет. Дисковый PNG-кеш выключен по умолчанию и находится в projects при включении; опциональный кеш исходных векторных областей хранится отдельно в store/cache.
Не удаляйте store, поколения, базу или volumes для переключения образов.

**English:** Run `start.cmd` or `./start.sh`, select a prepared root/region and
renderer. Existing images are reused; `--no-build` forbids compilation,
`--build` refreshes the explicitly selected family. The standard CPU/WGPU
binary can receive another missing local tag without rebuilding; CUDA is never
substituted. Existing tags and data are preserved. The tree above separates
writable projects/symbols from read-only source data and validated generations;
regional PostGIS keeps its named volume. YAML anchors remove duplicate declarations,
not security boundaries. Optional persistent PNG caching uses the project store; optional raw parent-area vector caching uses the separate writable store/cache bind. Neither adds a named Docker volume. Physical GPU operation still requires the actual strict probe.

## Медленная загрузка DuckDB Spatial / Slow extension download

По умолчанию Linux x86_64 получает точную подписанную версию DuckDB Spatial 1.4.3 из быстрой PyPI-копии: контейнер wheel **не устанавливается**, код из него не исполняется. Проверяются SHA-256 wheel и извлечённого бинарника, затем DuckDB проверяет собственную подпись и ABI при LOAD. Проверено побайтовое совпадение исходного официального бинарника (SHA-256 bd3077ba46c524a0440c810ae4067cee29e82ce4d95f40c44cfee1a5087d4afe); в тестовой среде загрузка 31,733,102 байт заняла 4,49 с. Скорость зависит от сети. При недоступности PyPI используется официальный репозиторий; Linux ARM64 остаётся на официальном источнике. Загрузки сохраняются в BuildKit cache; медленная активная передача прерывается по ограничению скорости, а не зависает на часы.

В PowerShell, если проект работает только на PostGIS/Tegola и не использует GeoParquet/DuckDB, облегчённая сборка:

```powershell
$env:MAP_DUCKDB_SUPPORT = '0'
docker compose build renderer-cpu
```

Для всех поддерживаемых источников оставьте значение 1 по умолчанию. При необходимости принудительно используйте только официальный сервер: `$env:MAP_DUCKDB_EXTENSION_SOURCE = 'official'`. В Linux/WSL: `MAP_DUCKDB_SUPPORT=0 docker compose build renderer-cpu`. Те же параметры поддерживает examples/compose.yml; выбирайте ваш профиль renderer/renderer-cpu/renderer-cuda. Пересборка не меняет существующие проекты, БД или cache тайлов.
