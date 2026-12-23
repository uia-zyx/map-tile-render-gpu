# Граница доверия HTTP (локальный редактор)

Map Tile Studio предназначен для одного доверенного оператора. Проектные пространства изолируют конфигурацию, ресурсы и кэш, но **не** являются аутентификацией или multi-tenant ACL. Не выставляйте порты приложения в публичный Интернет: используйте аутентифицированный reverse proxy/TLS, сетевые ограничения, quotas и управляемую конфигурацию источников. Внешнему клиенту (например, QGIS или серверному WMS-скрипту) с разрешённым Host доступны предусмотренные API; авторизацию обеспечивает ваш proxy/сеть.

По умолчанию нативный `MAP_BIND=127.0.0.1:8080`. В Docker процесс слушает контейнерный `0.0.0.0:8080`, а Compose публикует `127.0.0.1:${MAP_PORT:-8080}`. При переносе ранее открытого native LAN-сервера потребуется явно настроить `MAP_BIND`, firewall и `MAP_ALLOWED_HOSTS`; ошибки доступа возвращают 400/403 с понятным сообщением, а не открывают доступ автоматически.

Встроенный слой защиты проверяет canonical Host/HTTP authority каждого маршрута (включая карты, файлы и AI). Принимаются только `localhost`, `127.0.0.1`, `[::1]` и явно перечисленные оператором дополнительные адреса. Запрос с отсутствующим, двойным, некорректным или конфликтующим Host/authority отклоняется. Непредусмотренный Host блокируется даже при `Origin`, совпадающем с ним (защита от DNS rebinding).

Для приватного LAN:

```dotenv
MAP_HOST=192.168.1.5
MAP_ALLOWED_HOSTS=192.168.1.5,map-studio.lan,[fd00::1]
```

Список через запятую; допустимы только точные DNS-имена и IP (IPv6 в квадратных скобках), опционально `:порт`. Без порта разрешён любой используемый порт этого имени. Если указан порт, браузерный стандартный `80`/`443` может опускаться в Host; остальные порты должны совпадать. Wildcard, URL с путями и userinfo запрещены. Имена канонизируются без регистра; IPv6 сравнивается по нормализованному адресу.

Для удалённого защищённого HTTPS reverse proxy, который терминирует TLS и **сохраняет внешний Host**:

```dotenv
MAP_ALLOWED_HOSTS=maps.example.org
MAP_ALLOWED_ORIGINS=https://maps.example.org
```

При нестандартном внешнем порте укажите его в точном origin, например `https://maps.example.org:8443`. Если для имени указан хотя бы один explicit origin, браузерные записи с Origin допускаются только из именно перечисленных схем/портов (HTTP не становится неявным fallback). Список источников только дополнительное указание ожидаемой схемы/порта для TLS termination; он не разрешает CORS, не добавляет новый разрешённый Host и не подменяет аутентификацию. `X-Forwarded-Host` и `X-Forwarded-Proto` не используются при принятии решения; не передавайте прокси произвольный Host со стороны клиента. Настройки браузерного изменения AI-ключа дополнительно требуют собственного локального opt-in и разрешённого peer.

POST/PUT/PATCH/DELETE и другие не-read методы отклоняют cross-site/same-site Fetch Metadata; при наличии Origin он должен быть корректным HTTP-origin, с тем же canonical Host и effective port, либо явно настроенным HTTPS-origin для TLS proxy. Чужой Origin, `null`, двойной или некорректный Origin отклоняется. Native CLI/QGIS без Origin разрешены для допустимого Host. GET/HEAD/OPTIONS остаются совместимыми с WMS/XYZ и не требуют браузерного Origin; Host проверяется по-прежнему. Это дополнительная защита браузерного сценария, не защита от клиента, уже имеющего доступ к доверенной сети/прокси.

Локальные подпроцессы Poppler для загрузок PDF получают только ограниченное окружение PATH/HOME/TMPDIR/LC_ALL, без наследования AI API-ключа, DSN и остальных переменных сервера. Это не процессная песочница: храните приложение в изолированной среде и своевременно обновляйте poppler-utils.

Legacy rendered tiles and content-addressed user symbols are private browser caches, not public CDN/shared-proxy caches. Project API (including scoped symbol previews), AI settings, writes and failed requests carry `Cache-Control: no-store`; WMS/ZIP retain their existing no-store behavior. Public caching remains for static frontend build assets only. An authenticated proxy must also respect these policies and independently authorize every request.
