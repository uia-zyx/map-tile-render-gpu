# Диагностика, логирование и производительность / Observability

В Docker используются стандартные stdout/stderr контейнера, без второго
сервиса логирования. По умолчанию текстовые логи INFO содержат завершение
HTTP-запроса, статус, класс результата, идентификатор, время подготовки
ответа, HIT/MISS (если соответствующий API сообщает состояние кеша).
Входящие X-Map-Request-Id игнорируются; сервер сам выдаёт числовой
X-Map-Request-Id для поиска записи. Он уникален в рамках процесса, не между
перезапусками. URI, координаты, параметры SQL, запросы AI, ключи и пароли
не записываются. Идентификаторы слоёв в подробных логах берутся из
конфигурации и ограничены ASCII-идентификатором, а не произвольным текстом.

В `examples/.env` или корневом `.env`:

```dotenv
MAP_LOG_LEVEL=debug
MAP_LOG_FORMAT=json
```

Пересоздайте только используемый renderer (например, `renderer-cuda`);
повторный импорт и удаление базы не нужны:

```sh
docker compose up -d --no-deps --build --force-recreate renderer-cuda
docker compose logs -f --tail=100 renderer-cuda
```

`MAP_LOG_LEVEL=off|error|warn|info|debug|trace`, `MAP_LOG_FORMAT=text|json`.
Для нативного запуска работают те же переменные окружения. Явный RUST_LOG
переопределяет фильтр; не включайте без необходимости глобальный trace
сторонних SQL/HTTP библиотек: их собственные сообщения не относятся к
контракту редактирования данных приложения. По умолчанию подробные
сторонние сообщения отключены. JSON-поля: timestamp_unix_ms, level,
target, fields (вложенный объект с типизированными полями).

- `request_complete`: operation, request_id, status, duration_ms, outcome,
  cache. Время подготовки ответа **до отправки тела**, а не время получения
  последнего байта потокового экспорта.
- `source_failed`: layer, layer_index, error_class. Не распознаваемый
  внутренний сбой остаётся internal_error; журнал не выводит текст драйвера.
- `stage` и `layer_stage` (DEBUG): ожидание очереди и кеша, подключение,
  метаданные, SQL, декодирование PostGIS, рельеф, геометрия, растеризация,
  подписи/символы, PNG, WMS и ZIP. `incomplete` означает, что этап не достиг
  успешного завершения (сбой или отмена), а не установленный диагноз.
- `composite_stages` (DEBUG): сводка подготовки сцены, растеризации,
  композиции, подписей. Времена перекрывающихся задач не складываются в
  полную длительность; это wall-clock, не GPU kernel time.
- `/healthz` → `observability`: глобальные счётчики процесса, включая
  завершённые/отменённые запросы, ошибки, частичные ответы и суммарное время
  подготовки. Снимок приблизительный при конкуренции; перезапуск сбрасывает
  счётчики. Не метрики отдельного проекта.

Для поиска проблемы: включить DEBUG на время воспроизведения, найти ID
ответа в DevTools → Network → Headers, отфильтровать строки по request_id,
после диагностики вернуть INFO/WARN. DEBUG при огромном WMS может записать
много событий по тайлам и источникам; используйте ограниченное окно сбора.
Ни одна дополнительная выборка SQL, геометрия или пиксель для телеметрии
не вычисляется. Сбор полноценного GPU kernel profile и Prometheus histogram
остаются отдельным этапом. Не выводите полные логи сторонних сервисов.

## English

Set MAP_LOG_LEVEL=debug and MAP_LOG_FORMAT=json in the relevant .env, recreate
only the renderer, and read docker compose logs. Every routed response
has a process-local server-assigned X-Map-Request-Id; the supplied client ID
is ignored. Search for that ID in request_complete, source_failed, stage,
layer_stage and composite_stages. INFO is the default, DEBUG adds stage
durations and source identifiers. Data paths, request URIs and values,
credentials and raw SQL/driver errors are excluded from application events.
Explicit RUST_LOG takes precedence, so avoid enabling dependency trace logs.
Durations are wall-clock, including queue waits where indicated; the response
time stops when headers/body are ready, not after a streamed download.
Health contains process-global counters reset on restart. Timing of physical
GPU kernels and Prometheus collection are not included in this stage.
