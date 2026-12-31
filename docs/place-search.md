# Поиск адресов / Place search

Нажмите значок лупы на карте → введите название общедоступного места → Enter или «Найти» → выберите результат. Карта перейдёт к области результата; проект и стили не меняются. Запрос отправляется только вручную, без автодополнения.

## Локальный открытый Nominatim (без ключа)

**Прежде чем включать: [правила публичного сервиса OSMF Nominatim](https://operations.osmfoundation.org/policies/nominatim/).** Это ограниченный общественный сервер, а не бесплатная безлимитная инфраструктура. Разработчик/оператор приложения самостоятельно принимает решение о его использовании и отвечает за соблюдение правил.

Для одного локального доверенного экземпляра, например в `examples/.env.local` (при запуске через start.cmd/start.sh) или локальном `.env` рядом с выбранным compose:

```dotenv
MAP_NOMINATIM_ENDPOINT=
MAP_NOMINATIM_PUBLIC=1
```

Пересоздайте **один** выбранный контейнер рендера. Если используете прямой Docker Compose с `.env.local`, явно передайте `--env-file .env --env-file .env.local` (файл должен существовать) либо измените только локальный `.env`. Режим **выключен по умолчанию**. API-ключ не нужен. При отключении поставьте `MAP_NOMINATIM_PUBLIC=0`. Указанный собственный endpoint имеет приоритет; нет автоматического перехода на публичный сервер при его сбое.

Ограничения: только действия пользователя, максимум 1 исходящий запрос в секунду **на всё приложение** (не на отдельного пользователя), без массового поиска, автоматизации, периодических, систематических запросов или выгрузки списков. Серверный proxy идентифицирует приложение, выдерживает минимум 1.1 секунды между исходящими запросами, хранит до 1024 результатов в памяти до 24 часов и при перегрузке не повторяет запрос автоматически. При 429/503 публичного провайдера новые промахи кэша временно заблокированы; подсказка и атрибуция видны до отправки запроса. Для публичного режима необходим доступный на запись общий `MAP_PROJECTS_DIR`: эксклюзивная файловая блокировка не позволяет двум CPU/GPU процессам одного хранилища одновременно обращаться к сервису. Не удаляйте файл блокировки во время работы. Разные хранилища/машины не синхронизируются; **не включайте режим на нескольких экземплярах одного приложения или в общедоступных/масштабируемых развёртываниях**. При необходимости большего объёма используйте собственный сервер или авторизованного провайдера.

## Собственный или авторизованный сервер

`MAP_NOMINATIM_ENDPOINT=https://geocoder.example.invalid/search` (замените на адрес собственного сервиса или провайдера, которого вправе использовать). После изменения пересоздайте контейнер рендера. HTTP разрешён только на private/loopback IP; в контейнере loopback означает сам контейнер. Для удалённого провайдера нужен HTTPS. На Windows Docker Desktop собственный сервис на хосте можно указать как `http://host.docker.internal:8081/search` с фактическим портом; сервис в той же Docker-сети — по его имени. DNS-адреса закрепляются при старте, перенаправления, URL из браузера, прокси и link-local metadata не разрешены. Собственный режим сохраняет кэш 256 запросов на час и ограничение 1 исходящего запроса в секунду на процесс.

Запрос передаёт только введённую строку и язык UI выбранному сервису. **Не вводите личные данные или конфиденциальную информацию**; провайдер может их хранить. Studio не записывает текст запроса в логи. До 8 результатов, ограничение ответа 128 KiB, тайм-аут 8 сек. Если поиск недоступен, карта работает независимо.

---

Click the map search icon → enter a public place or name → Enter or Search → pick a result. The map pans/fits the result, without saving project changes. No autocomplete.

## Local public Nominatim (no API key)

**Before enabling: [OSMF public Nominatim usage policy](https://operations.osmfoundation.org/policies/nominatim/).** This is a limited community service, not unlimited free infrastructure. The application developer/operator must make the deliberate, informed decision and is responsible for compliance.

For one local trusted instance, e.g. `examples/.env.local` when using start.cmd/start.sh, or your local `.env` next to the selected Compose file:

```dotenv
MAP_NOMINATIM_ENDPOINT=
MAP_NOMINATIM_PUBLIC=1
```

Recreate **one** selected renderer container. With direct Compose, explicitly include `--env-file .env --env-file .env.local` if that override file exists, or edit only your local `.env`. Public mode is **off by default**, needs no key, and can be disabled by setting `MAP_NOMINATIM_PUBLIC=0`. A separately configured custom endpoint takes priority; its failure does not fall back to the public service.

Manual end-user searches only; at most 1 outbound request per second **for the entire application** (not per user). No bulk, automated, periodic, systematic requests or list extraction. The server proxy identifies the app, spaces outgoing requests at least 1.1 seconds apart, caches up to 1024 results in memory for 24 hours, and does not retry automatically. On upstream 429/503, new cache misses are temporarily blocked; policy notice and attribution are shown before sending. Public mode requires a writable shared `MAP_PROJECTS_DIR`: a lifetime file lease prevents two CPU/GPU processes sharing that store from simultaneously using the service. Never remove the lock during operation. Different stores/machines do not share the limiter; **do not enable multiple instances of the application or use this mode in public/scaled deployments**. Use an authorized provider or self-host for heavier usage.

## Your own or authorized server

Set `MAP_NOMINATIM_ENDPOINT=https://geocoder.example.invalid/search` to your own or authorized Nominatim-compatible endpoint. Recreate the renderer. HTTP is allowed only for explicitly configured private/loopback addresses; Docker loopback is the container itself. Remote providers require HTTPS. On Windows Docker Desktop use `http://host.docker.internal:8081/search` with the actual port for your own host service; use the service name on the same Compose network. DNS is pinned at startup. Redirects, browser-selected destinations, proxies and link-local metadata are prohibited. Custom mode keeps a 256-entry one-hour result cache and one outbound request per second per process.

Only the submitted text and UI language are shared; **do not enter personal or confidential data**, as providers may retain it. Studio does not log query text. Up to 8 results, 128 KiB response, 8-second timeout. Maps remain available independently. [Nominatim Search API](https://nominatim.org/release-docs/latest/api/Search/).

## Photon (альтернативный API)

В Settings → «Поиск адресов и мест» можно выбрать Nominatim или Photon; выбор не меняет проект и не отправляет запрос автоматически. Оператор задаёт разрешённые endpoints на сервере.

В локальном example готов выбранный интернет-сервис Photon demo: `MAP_PHOTON_PUBLIC=1`, `MAP_PHOTON_ENDPOINT=`. Это только для редких ручных запросов, без ключа, без гарантии доступности. [Условия демо Photon](https://github.com/komoot/photon#demo-server). Ограничение RustMap: до 10 новых запросов за 24 часа на общее локальное хранилище, интервал 60 секунд, ответы в памяти до 24 часов. Счётчик и время сохраняются без текста запросов в файле блокировки. Для обычного production Compose демонстрационный сервис выключен; для частого поиска используйте свой/авторизованный API:

```dotenv
MAP_PHOTON_PUBLIC=0
MAP_PHOTON_ENDPOINT=http://photon:2322/api/
```

Пересоздайте контейнер рендера после изменения настроек. Сервис не выполняет запросы или fallback при открытии карты; только ручная отправка выбранному провайдеру. Nominatim public по-прежнему требует явного согласия оператора с его политикой.
