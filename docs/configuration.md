# Configuration / Настройки

## Быстрый запуск

- Корень: `start.cmd` / `./start.sh`; `.env` создавать не обязательно. При необходимости скопируйте короткий `.env.example` в `.env`.
- Региональный пример: `cd examples` → `docker compose up -d --build`. Один Compose подготавливает новый регион, а существующее проверенное поколение не переимпортирует. По умолчанию точный PBF Северного Кавказа от 29.12.2026; для другого региона задайте каталог и имя файла в `.env.local`. Python на хосте не требуется.
- Необязательный `.env.local` имеет приоритет над `.env` при запуске через launcher; переменные shell имеют приоритет над обоими. Для ручного Compose укажите оба `--env-file` только если `.env.local` существует. Не создавайте пустой файл ради запуска.
- Расширенные справочники [корня](../.env.advanced) и [примера](../examples/config/.env.advanced) **не загружаются**. Скопируйте только нужную строку (без `#`) в `.env.local`. Не копируйте все параметры: иначе будущие улучшения defaults окажутся замаскированы старым override.

Управляемые региональные векторные проекты используют единый Tegola-кеш. Для активного поколения нужен проверенный манифест и настроенный менеджер (см. [Tegola](TEGOLA_NATIVE_CACHE.md)); без активного поколения запрос завершается явно, без SQL-отката. Растровый кеш можно отключить через `MAP_RASTER_SOURCE_CACHE_DIR=`. Импорт, права, существующие таблицы, тома и данные не меняются. CPU, GPU, WMS и PostgreSQL ресурсные настройки сохраняются.

### Существующая установка

До `git pull` сделайте приватную резервную копию существующего `.env` вне Git и не удаляйте оригинал. Если вы уже изменили его, сохраните изменённые строки (особенно путь к PBF, пароль PostgreSQL, reader password и, если задан, `REGION_PG_MAX_CONNECTIONS=800`) в существующий или новый **игнорируемый** `.env.local`, предварительно проверив, что не затираете ваши override. Затем обновите версию репозитория обычным Git способом; Git не перезаписывает конфликтующие локальные правки автоматически. Не используйте `git reset --hard`, `docker compose down -v`, не меняйте `COMPOSE_PROJECT_NAME` и пароли действующей БД ради перехода на короткий конфиг. Повторный импорт не нужен. Остальные параметры работают как раньше; удалённые настройки старого векторного кеша теперь игнорируются.

Пример override для собственного локального сервера (`examples/.env.local`, не коммитить):

```dotenv
MAP_PBF_DIRECTORY=C:/GIS
MAP_PBF_FILE=my-region.osm.pbf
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

The launcher automatically adds `.env.local` if it exists. Shell variables take precedence. Managed regional vector projects require an active verified Tegola generation; no legacy vector-cache or SQL fallback is available. See [Tegola native cache](TEGOLA_NATIVE_CACHE.md). Disable the independent raster source cache with `MAP_RASTER_SOURCE_CACHE_DIR=`. CPU/GPU, WMS, import and PostgreSQL resource settings are unchanged.

Before pulling an update, back up your existing `.env` privately outside Git and preserve your custom values (including an existing `REGION_PG_MAX_CONNECTIONS=800` override if used) in `.env.local` without overwriting existing overrides. Never replace passwords for an existing database or change its Compose project name as part of this migration. Git protects conflicting local edits; do not use destructive reset or volume deletion. No import is required to adopt the shorter configuration. Removed old vector-cache options are ignored. Keep real credentials and API keys out of Git. The public sample credentials are for an isolated local demo only. A configured Nominatim service must be authorized or self-hosted; public OSMF mode is disabled by default and requires a deliberate local opt-in after reading [the usage policy](https://operations.osmfoundation.org/policies/nominatim/) ([configuration](place-search.md)).
