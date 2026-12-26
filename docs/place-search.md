# Поиск адресов / Address search

Лупа на карте → адрес или название → Enter или кнопка поиска → выбрать результат. Карта перейдёт к области результата; проект и стили не меняются. Поиск только вручную, без автодополнения. 

Настройка: `MAP_NOMINATIM_ENDPOINT=https://geocoder.example.invalid/search` (замените на адрес собственного сервиса или провайдера, которого вы вправе использовать). По умолчанию пусто. После изменения пересоздайте контейнер рендера. Для собственного локального сервиса HTTP разрешён только на private/loopback IP; в контейнере loopback означает сам контейнер. Для удалённого провайдера нужен HTTPS. При старте закрепляются DNS-адреса, после изменения DNS перезапустите сервер. Перенаправления, URL из браузера, прокси и link-local metadata не разрешены. Публичный OSMF Nominatim не встроен и не разрешён. [Политика публичного сервиса](https://operations.osmfoundation.org/policies/nominatim/).

Поиск передаёт только введённую строку и язык UI выбранному оператором сервису. Не вводите конфиденциальные данные; сторонний провайдер может их хранить. В логах Studio строка не записывается. Кэш результатов в памяти до 256 запросов на час, глобальный для процесса лимит одного исходящего запроса в секунду (не межсерверный). 8 результатов, ограничение ответа 128 KiB, тайм-аут 8 сек, без массовых запросов. Источник данных указан в результатах. Если провайдер не отвечает при старте или запросе, карта работает независимо.

---

Click the map search icon → type a location → press Enter or Search → pick a result. The map pans/fits the result, without saving project changes. No autocomplete.

Set `MAP_NOMINATIM_ENDPOINT=https://geocoder.example.invalid/search` to your own or authorized Nominatim-compatible endpoint; blank disables search. Recreate the renderer after changes. HTTP is allowed only for explicitly configured private/loopback addresses; Docker loopback is the renderer container itself. Remote providers require HTTPS. DNS is pinned at startup; restart after endpoint DNS changes. Redirects, request-selected destinations, proxies and link-local metadata are prohibited. The public OSMF service is not built in or allowed. [Public service policy](https://operations.osmfoundation.org/policies/nominatim/).

Only the submitted text and UI language are shared; do not enter confidential data, as the provider may retain it. Studio does not log query text. In-memory cache: 256 queries for 1 hour; one outbound request per second per server process, not a distributed limiter. Up to 8 results, 128 KiB response, 8-second timeout; no bulk lookup. Attribution is shown with results. Maps remain available independently. [Nominatim Search API](https://nominatim.org/release-docs/latest/api/Search/).
