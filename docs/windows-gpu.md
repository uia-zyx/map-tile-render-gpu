# NVIDIA на Windows: Vulkan, OpenGL/WSLg, Direct3D 12 и CUDA

Docker Desktop на Windows с WSL2 предоставляет NVIDIA GPU-PV прежде всего для
вычислений. Рабочий CUDA-процесс или `nvidia-smi` **не доказывает**, что Linux
контейнеру доступен графический Vulkan. Не устанавливайте Linux-драйвер NVIDIA
в WSL: графический драйвер предоставляет Windows.

## Экспериментальная диагностика OpenGL через WSLg

Для Linux-контейнера уже есть WGPU OpenGL (`MAP_GPU_BACKEND=gl`). WSLg может
ускорять OpenGL через Mesa D3D12 и виртуальный GPU. В репозитории есть отдельный
opt-in Compose override `compose.gpu.wslg-gl.yml` (root и Monaco).
Он не меняет действующий Vulkan/CPU-профиль.

Обычно launcher выбирает режим из одного `compose.yml`: `python3 tools/start_renderer.py --example`.
Для явной диагностики WSLg без запуска приложения используйте
`python3 tools/start_renderer.py --example --mode wslg-gl --probe-only`
из WSL. Прямые команды с двумя файлами ниже оставлены для совместимости
и диагностики `glxinfo`.

Предварительно нужны Windows с актуальным WSL2, WSLg, драйвером NVIDIA,
Linux-контейнеры Docker Desktop с интеграцией WSL либо Docker daemon,
запущенный в WSL-дистрибутиве. Доступность путей и устройств определяется
тем daemon, которому CLI посылает команды, а не только текущим терминалом.

Выполните **из Linux-терминала WSL2**, из корня репозитория:

```sh
# Только чтение состояния; не устанавливает драйвер и не меняет Docker.
wsl.exe --version
docker context show
test -c /dev/dxg && ls -ld /usr/lib/wsl/lib /mnt/wslg/.X11-unix
printf 'DISPLAY=%s\n' "$DISPLAY"

# Уточните имя, если у машины несколько NVIDIA GPU.
export MAP_WSLG_GPU_NAME=NVIDIA

docker compose -f examples/osm-postgis/compose.yml \
  -f examples/osm-postgis/compose.gpu.wslg-gl.yml build renderer

docker compose -f examples/osm-postgis/compose.yml \
  -f examples/osm-postgis/compose.gpu.wslg-gl.yml run --rm --no-deps renderer --gl-info

docker compose -f examples/osm-postgis/compose.yml \
  -f examples/osm-postgis/compose.gpu.wslg-gl.yml run --rm --no-deps renderer --gpu-info
```

Для корневого приложения вместо двух файлов из examples используйте
`compose.yml` и `compose.gpu.wslg-gl.yml`.

- `--gl-info` запускает `glxinfo -B`. Ищите `Accelerated: yes` и правильное
  имя D3D12 renderer. `llvmpipe`, `softpipe`, WARP или косвенная программная
  отрисовка не подтверждают физический GPU.
- `--gpu-info` запускает **тот же WGPU pipeline**, что и HTTP renderer.
  Требует реальный адаптер запрошенного vendor и подтверждённый тип.
  Только успешный запуск с `hardware_confirmed: true`, `software: false`
  и vendor `0x10de` удовлетворяет строгому NVIDIA-профилю.
- Если оба теста прошли, запустите соответствующий Compose через
  `up -d --build`; проверьте `/healthz`.
- Если GLX показывает ускоренный D3D12 с NVIDIA, но WGPU возвращает unknown
  vendor/type, это не обязательно отсутствие графического ускорения.
  Microsoft документирует такое поведение Mesa WSLg: PCI ID может быть
  `0xffffffff`, строка GL vendor — Microsoft. WGPU 24 может вернуть
  ID 0 и тип Other. Нельзя подставлять `0x10de` по тексту GL renderer
  и объявлять это доказательством NVIDIA. Этот строгий профиль в таком
  случае **завершится с ошибкой**. Это сознательное ограничение, не
  рекомендация выключить строгую проверку.
- Если daemon не видит `/dev/dxg` или bind-пути WSLg, не создавайте пустые
  каталоги вместо них и не запускайте контейнер с `--privileged`.
  Сверьте Docker context и используйте поддерживаемый WSL2 daemon.
  Возможности Docker Desktop и native Docker в WSL-дистрибутиве различаются.

Профиль предоставляет только `/dev/dxg`, read-only WSL driver libraries и
X11 socket. Проброс X11 сокета даёт контейнеру доступ к локальному дисплею
WSLg: используйте этот opt-in только с доверенным образом на своей машине.
Не применяйте `xhost +`. Не включены Wayland/PulseAudio sockets, privileged,
весь /dev или монтирование домашнего каталога. NVIDIA reservation указывает
`count: all`, поскольку NVIDIA описывает ограничение WSL на выбор GPU через
reservation по индексам. Mesa-переменная выбирает адаптер по имени, но
не заменяет проверку WGPU vendor или hardware.

Наличие Mesa D3D12 подтверждается в официальном
[списке файлов Debian Bookworm](https://packages.debian.org/bookworm/amd64/libgl1-mesa-dri/filelist);
совместимость конкретных Windows driver / WSL / Docker не гарантируется.
Физическая Windows/NVIDIA на нашем CI недоступна: проверка Compose и
программного Linux GL не является физическим WSLg тестом.

## Другие архитектуры

### Нативный Windows Direct3D 12 (не Linux Docker)

Тот же WGPU API поддерживает DX12 на Windows. Для отдельного нативного
сервера можно включить Windows-specific feature `wgpu/dx12` и параметр
`MAP_GPU_BACKEND=dx12`; на Linux он должен явно отклоняться. Это сохраняет
существующий WGSL rasterizer, маски, MSAA, цветовую композицию и строгую
проверку vendor. База PostGIS остаётся в Docker; нативный renderer
обращается к отдельно опубликованному localhost порту. Понадобятся
портируемый каталог лицензированных шрифтов (сейчас путь Linux),
GDAL/Poppler из PATH, Windows-specific build/lock dependencies и
Windows CI. Это отдельная реализация, а не изменение настройки Vulkan
в Linux-контейнере. Не заявляется готовым backend.

### CUDA compute rasterizer (предпочтительная новая ветка для NVIDIA Docker Desktop)

CUDA в WSL2 — официально поддерживаемый вычислительный путь. Его можно
использовать для внеэкранного рендера PNG, но это **новый rasterizer**,
не переключатель WGPU и не OpenGL-CUDA interop (последний не поддерживается
NVIDIA под WSL).

Предлагаемая архитектура:

1. Выделить интерфейс `render_masked(vertices, masks)` с WGPU, CPU и
   опциональной CUDA реализациями. Переиспользовать CPU PostGIS/GDAL,
   подготовку геометрии, кэш и декораторы подписей/символов.
2. CUDA feature/image отдельно от базового CPU/Vulkan образа. Динамически
   обнаруживать настоящий CUDA Driver API, выбирать устройство по
   фактическому имени/UUID/compute capability, проверять контекст,
   выделение памяти и запуск контрольного ядра. Не считать наличие
   `nvidia-smi` достаточным и не возвращать CPU результат под именем CUDA.
3. Подготовить bounded per-tile triangle bins с сохранением исходного
   порядка. CUDA kernel обрабатывает пиксели/сэмплы параллельно, используя
   тот же top-left edge rule, four-sample MSAA и premultiplied source-over,
   что существующий CPU reference. Без unordered atomics для
   полупрозрачных слоёв; маски применяются в том же порядке и с тем же
   ограничением восьми coverage-слоёв. Объединённый композит передаёт
   совместимые меши пачкой. Reuse device buffers/stream, один readback
   RGBA на пачку, PNG/текстовые overlay по текущему контракту.
4. Ограничения на размер мешей и mask atlas, число triangle-bin ссылок и
   GPU pixel-work, таймауты и очереди; превышение или ошибка CUDA в
   строгом режиме должны возвращать явную ошибку, а не CPU.
5. Сначала автоматические CPU-reference parity tests для alpha/дыр/shapes,
   масок/порядка и границ тайлов. Затем **реальный NVIDIA kernel + GPU-only
   tests** на Windows Docker Desktop и Linux NVIDIA: точность RGBA с
   документированным допуском, WMS/XYZ/ZIP parity, холодный/тёплый кэш,
   CPU/GPU время и память. Только после этого заявлять CUDA renderer
   работоспособным/быстрым на физическом GPU.

Ссылки на первичные источники:
- [Docker Desktop GPU support](https://docs.docker.com/desktop/features/gpu/)
- [Microsoft WSLg container examples](https://github.com/microsoft/wslg/blob/main/samples/container/Containers.md)
- [Microsoft WSLg GPU selection](https://github.com/microsoft/wslg/wiki/GPU-selection-in-WSLg)
- [Mesa D3D12](https://docs.mesa3d.org/drivers/d3d12.html)
- [NVIDIA CUDA on WSL: limitations](https://docs.nvidia.com/cuda/wsl-user-guide/#wsl-system-requirements-and-limitations)

#### Конкретный CUDA PoC и критерий готовности

Сначала независимо от приложения проверьте, что Docker Desktop способен
**выполнить ядро**, а не только вывести сведения об устройстве. Документация
Docker предлагает этот тест (он скачает официальный контейнер при отсутствии
локального образа):

```powershell
docker run --rm --gpus all nvcr.io/nvidia/k8s/cuda-sample:nbody nbody -gpu -benchmark
```

Сохраните вывод с моделью GPU и успешным benchmark. Если CUDA kernel не
выполняется, сначала исправляется WSL2 GPU-PV на Windows; другой GPU backend
внутри контейнера не создаст отсутствующее устройство.

Конкретный PoC для текущего кода:

- На границе Rust/CUDA использовать текущий `#[repr(C)] Vertex` ровно 32 байта
  (offsets: pos=0, color=8, inside_color=24, mask_id=28), с проверками layout
  в Rust и `static_assert` в CUDA. Не менять модель данных/тайловые API.
  Маски — максимум 8 байтовых массивов по 256×256, mask_id 0 означает
  отсутствие маски, прочие индексы с единицы. Валидация треугольников
  проверяет вырожденность, конечность координат и одинаковые style attributes
  внутри каждого треугольника, или явно реализует интерполяцию, если входной
  контракт разрешает различия.
- Один CUDA thread на пиксель четырёхсэмплового изображения, 16×16 threads
  на блок. CPU строит CSR-список ссылок на треугольники для 16×16 pixel bins,
  сохраняя исходный порядок треугольников в каждом bin. Ориентация, clipped
  bounding box и top-left edge rule повторяют `cpu_masked`.
- Kernel обходит упорядоченные references, вычисляет coverage четырёх
  сэмплов, применяет 8-bit coverage mask и premultiplied source-over в
  регистрах каждого thread. После resolve выводит 256×256×4 байта.
  Existing `unpremultiply` можно оставить после readback. Согласовать
  rounding с CPU reference и проверить допустимые отклонения от WGPU UNORM
  MSAA, не заявлять байтовое равенство разных backend без теста.
- Текущий предел 4 млн vertices уже требует до 128 MB vertex data;
  худший прямой binning без лимита способен создать сотни миллионов
  references. Для CUDA отдельно ограничивать сумму bin references,
  число sample tests/pixel-work и суммарный GPU memory в запросах.
  Избыточная сцена отвергается явно или разрезается в порядке рисования
  с сохранением накопленных четырёх сэмплов; нельзя усекать геометрию,
  переставлять треугольники или смешивать прозрачные пиксели unordered atomic.
- Реализация через опциональный CUDA Driver API (`libcuda.so.1`), с
  `cuInit`, `cuDeviceGetCount`, `cuDeviceGet`, name/UUID, capability,
  реальным `cuModuleLoadData` и `cuLaunchKernel` + проверкой readback
  контрольного ядра. Сгенерированный PTX/cubin должен идти из
  проверяемого исходника `nvcc`, version/target выбираются под фактическую
  GPU/драйвер; не поставлять Windows/Linux NVIDIA driver внутри контейнера.
  Программный или mock CUDA результат не считается проверкой.
- Контекст CUDA текущий для thread, а существующие вызовы `render_masked`
  идут через `spawn_blocking`. Использовать dedicated renderer worker
  или корректные RAII push/pop context в каждом вызывающем thread.
  Переиспользовать bounded buffers, не злоупотреблять pinned host memory
  (ограничена в WSL2). GPU backend reported как CUDA только после
  успешного контекста и реального контрольного kernel. В CUDA strict mode
  ошибка драйвера, GPU allocation или kernel не должна переводить запрос на CPU.
- В текущем сервере точки интеграции — `App::new`, общий GPU handle в
  `App`, `gpu.render_masked` в `main.rs` и `composite.rs`. Единственный
  backend interface сохраняет один composite pipeline, общие маски,
  labels/icons, PNG cache и XYZ/WMS/ZIP. Не переписывать GDAL/PostGIS ради
  CUDA. Выделить независимый `--cuda-info` probe и health metadata,
  Dockerfile CUDA feature/profile с NVIDIA compute/utility и `count: all`.
- Верификация: 1) CPU oracle с edge seams, масками, alpha, overlapping
  triangles и ordered compositing; 2) compile CUDA kernel; 3) **реальное**
  выделение/launch/readback на пользовательском NVIDIA Windows Docker;
  4) image parity на настоящем Monaco и независимых fixtures; 5) measured
  benchmark холодного и тёплого рендера, memory limits и error paths.
  Нельзя подтверждать ускорение на основании только CPU-тестов.

В текущей проверочной Linux среде нет `nvcc`, CUDA runtime/Driver API
libraries, `nvidia-smi`, `/dev/nvidia*` или `/dev/dxg`. Поэтому ни CUDA
kernel, ни физический DX12/WSLg backend здесь не запускались. Не выдаём
план за работающий GPU renderer и не включаем CUDA по умолчанию.
