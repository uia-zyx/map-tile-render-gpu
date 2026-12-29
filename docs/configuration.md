# Configuration / Настройки

## Быстрый запуск

- Корень: `start.cmd` / `./start.sh`; `.env` создавать не обязательно. При необходимости скопируйте короткий `.env.example` в `.env`.
- Региональный пример: в `examples/.env` укажите PBF и, при необходимости, параметры рельефа. Импорт и сервер используют одинаковые параметры БД и один store, но запускаются отдельно. `start.cmd` → Региональный пример или `python tools/start_renderer.py --example`.
- Необязательный `.env.local` имеет приоритет над `.env` при запуске через launcher; переменные shell имеют приоритет над обоими. Для ручного Compose укажите оба `--env-file` только если `.env.local` существует. Не создавайте пустой файл ради запуска.
- Расширенные справочники [корня](../.env.advanced) и [примера](../examples/config/.env.advanced) **не загружаются**. Скопируйте только нужную строку (без `#`) в `.env.local`. Не копируйте все параметры: иначе будущие улучшения defaults окажутся замаскированы старым override.

CPU threads, WMS workers, PostGIS resource profile, OSM cache/threads и выбор GPU через launcher по-прежнему автоматически определяются доступными ресурсами. Настроенные ранее limits, query/scene/cache policy, региональные persistent caches, PNG cache и debug JSON logging сохранены в автоматически подключаемых `examples/config/*.env` (корневой Compose без изменений). Настройки импорта, права, существующие таблицы, тома и данные не меняются. Для отключения растрового кэша явно задайте `MAP_RASTER_SOURCE_CACHE_DIR=`. Для отключения parent vector cache — `MAP_POSTGIS_PARENT_ZOOM=off`. Региональный exact PostGIS disk cache включён (root выключен), без общей квоты по умолчанию (`unlimited`), с резервом 5120 МиБ, максимумом записи 32 МиБ и TTL 86400 с; условия и ограничения в [контракте кеша](COMPOSITE_CACHE.md). `MAP_RENDER_MAX_ACTIVE=2` и `MAP_POSTGIS_POOL_IDLE_PER_DSN=2` остаются измеренными безопасными значениями. Экспериментальные `auto` включаются только явным override (2–4 на основе фактической нагрузки). Увеличение активных задач не показало прироста пропускной способности в контрольном CPU тесте; адаптация сокетов уменьшила повторные подключения в отдельном эксперименте. См. [проверки](postgis-query-cache.md).

### Существующая установка

До `git pull` сделайте приватную резервную копию существующего `.env` вне Git и не удаляйте оригинал. Если вы уже изменили его, сохраните изменённые строки (особенно путь к PBF, пароль PostgreSQL, reader password и, если задан, `REGION_PG_MAX_CONNECTIONS=800`) в существующий или новый **игнорируемый** `.env.local`, предварительно проверив, что не затираете ваши override. Затем обновите версию репозитория обычным Git способом; Git не перезаписывает конфликтующие локальные правки автоматически. Не используйте `git reset --hard`, `docker compose down -v`, не меняйте `COMPOSE_PROJECT_NAME` и пароли действующей БД ради перехода на короткий конфиг. Повторный импорт не нужен. Любой прежний явный параметр работает как раньше.

Пример override для собственного локального сервера (`examples/.env.local`, не коммитить):

```dotenv
OSM_PBF=C:/GIS/my-region.osm.pbf
# Supply your existing DB credentials; for a NEW installation choose strong random ones.
# POSTGRES_PASSWORD=...
# MAP_READER_PASSWORD=...
# REGION_PG_MAX_CONNECTIONS=800  # keep only if this is your existing explicit value
# MAP_NOMINATIM_ENDPOINT=http://host.docker.internal:8081/search
# MAP_NOMINATIM_PUBLIC=0 # explicit local opt-in only after reading docs/place-search.md
# MAP_AI_ENABLE=1
# MAP_AI_BASE_URL=https://api.openai.com/v1
# MAP_AI_MODEL=...
# MAP_AI_API_KEY=...
```

Публичные демонстрационные пароли в tracked `.env` только для local demo с непубликуемым портом PostgreSQL. Никогда не используйте их на общей машине и не меняйте действующие credentials автоматически. Поиск через собственный или авторизованный Nominatim endpoint; публичный OSMF режим выключен по умолчанию и включается только локальным оператором после чтения [правил](https://operations.osmfoundation.org/policies/nominatim/) (см. [настройку](place-search.md)). Внешний AI не включается сам.

## Quick start (EN)

Root: run `start.cmd` or `./start.sh`; `.env` is optional. The regional example ships a compact `examples/.env` with the PBF, import/terrain choices, port, renderer, optional place search and public local-only demo credentials. The [root](../.env.advanced) and [regional](../examples/config/.env.advanced) advanced references are commented documentation, never auto-loaded. Copy only an intentional override into the ignored `.env.local`.

The launcher automatically adds `.env.local` if it exists. For direct Compose name both env files only when the override file exists. Shell variables take precedence. CPU threads, WMS workers, PostgreSQL resource profile, and OSM import cache/threads retain their automatic settings; the launcher probes GPU availability. Existing tuned regional cache budgets and debug JSON logging remain defaults in `examples/config/*.env`, loaded automatically by regional Compose. Exact managed PostGIS disk cache stays enabled in the regional example and disabled in root; `unlimited` quota, 5120 MiB reserve, fixed 32 MiB max per entry and default TTL 86400 s. The render-active and per-DSN idle socket defaults stay fixed at 2. Opt into the experimental adaptive `auto` modes explicitly; no CPU throughput gain was established in the 2/4-worker test. To disable the raster source cache, set `MAP_RASTER_SOURCE_CACHE_DIR=` explicitly; use `MAP_POSTGIS_PARENT_ZOOM=off` for the parent vector cache.

Before pulling an update, back up your existing `.env` privately outside Git and preserve your custom values (including an existing `REGION_PG_MAX_CONNECTIONS=800` override if used) in `.env.local` without overwriting existing overrides. Never replace passwords for an existing database or change its Compose project name as part of this migration. Git protects conflicting local edits; do not use destructive reset or volume deletion. No import is required to adopt the shorter configuration. Keep real credentials and API keys out of Git. The public sample credentials are for an isolated local demo only. A configured Nominatim service must be authorized or self-hosted; public OSMF mode is disabled by default and requires a deliberate local opt-in after reading [the usage policy](https://operations.osmfoundation.org/policies/nominatim/) ([configuration](place-search.md)).
