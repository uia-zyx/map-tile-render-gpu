# Исторические картографические шрифты / Historical cartographic fonts

## Установка

Движок умеет использовать девять локальных точных начертаний из каталога КБ «Панорама». Файлы шрифтов **не входят** в репозиторий и Docker-образ. Оператор отвечает за получение оригинальных файлов у правообладателя и соблюдение условий их лицензии. Указание семейства в проекте не скачивает и не устанавливает файл.

1. Официальное описание и список файлов: <https://gisinfo.ru/products/rulfonts.htm>. Официальный пакет: <https://gisinfo.ru/download/?id=97>. Извлеките файлы из официального комплекта либо скопируйте их из уже законно установленного набора шрифтов. Не запускайте незнакомые установщики.
2. Создайте `store/style/fonts/historical` рядом с корневым `compose.yml`, либо `examples/store/style/fonts/historical` для запуска примера. Поместите туда файлы с исходными именами из таблицы, без переименования посторонних шрифтов. Существующее read-only подключение `store/style` достаточно; отдельный том не требуется. Эти файлы игнорируются Git и Docker build context.
3. Перезапустите renderer. Для локального запуска вне Docker можно указать каталог администратором в `MAP_HISTORICAL_FONT_DIR`. Браузер/проект не может задать путь или URL шрифта. Поддерживаются только файлы до 4 МиБ с валидными контурами базовых русских, латинских букв и цифр. Ошибочные, отсутствующие или неподдерживаемые начертания не появляются в каталоге. Вариант начертания фиксирован, без искусственного наклона/утолщения.
4. Выберите шрифт в «Карта и стили → Подписи → Шрифт и начертание», либо заново примените соответствующий исторически вдохновлённый стиль. В библиотеке видны код локального файла, встроенное имя фактического шрифта (если оно прочитано), имя файла и предупреждение о лицензии; образец PNG рисует собственный серверный движок.

Файлы фиксируются в памяти до перезапуска, их байты входят в ключ дискового кэша готовых изображений. Замена файлов требует перезапуска. Явно выбранный и сохранённый локальный шрифт без соответствующего файла не подменяется незаметно. Только при выборе роли пресета, когда оригинальный файл отсутствует или некорректен, используется указанное ниже обычное свободное начертание; его настоящее название и код сохраняются в стиле.

| Код | Оригинальный файл | Роль | Обычная свободная замена |
|---|---|---|---|
| Ч-122 | `Ch122.ttf` | крупные населённые пункты | DejaVu Sans Condensed Bold |
| Т-132 | `T132.ttf` | города, сельские поселения, отметки высот | Liberation Serif Bold |
| Р-131 | `P131.ttf` | второстепенные/обычные подписи | Liberation Sans Regular |
| Р-152 | `P152.ttf` | широкие полужирные подписи | Liberation Sans Bold |
| Д-432 | `D432.ttf` | курсивная подпись поселения | Liberation Serif Bold Italic |
| До-431 | `Do431.ttf` | остовный курсив поселения (альтернатива Д-432) | Liberation Serif Bold Italic |
| Д-231 | `D231.ttf` | станции, прямой курсив | Liberation Serif Regular |
| Бм-431 | `Bm431.ttf` | реки, водные объекты, географические названия | Liberation Serif Italic |
| Д-431 | `D431.ttf` | названия форм рельефа | Liberation Serif Italic |

Источник назначения: предоставленное издание условных знаков для 1:200 000 и 1:500 000, PDF стр. 26–30 и 41, таблицы 21–25. Это **не подтверждение** размеров или полного соответствия условным знакам масштаба 1:50 000. Текущие роли пресета не означают, что все категории объектов уже выделены отдельными слоями. Шрифты 1/2 для одних цифр и другие семейства, которые не обеспечивают обязательные базовые кириллицу/латиницу, здесь не заявлены как полноценные текстовые начертания.

Официальное сообщение 25.04.2013 упоминает свободную лицензию для тогдашнего набора: <https://www.gisinfo.net/php/new/news.htm?year=2013>. Сообщение 27.02.2024 описывает версию шрифтов 3.1: <https://www.gisinfo.net/php/new/news.htm?year=2024>. Актуальный пакет на момент проверки не скачался с официального хоста; лицензию на перераспространение конкретной версии и подлинные бинарные файлы подтвердить не удалось. Поэтому файлы не распространяются с кодом. Проверка нативного чтения и отрисовки использует явно помеченный открытый тестовый шрифт, а не оригинальный комплект. Не заявляется проверка подлинности файла по одному имени или полная поддержка всех мировых письменностей.

## English quick start

Obtain the original files legally from the publisher. Place them with the listed basenames in `store/style/fonts/historical` or `examples/store/style/fonts/historical`; restart the renderer. The existing read-only style store mount is sufficient. Native server operators can instead set `MAP_HISTORICAL_FONT_DIR`. These files are never downloaded by the app and are excluded from Git and Docker build context. Valid installed faces are shown in the label font catalogue, with the actual internal face name when available, file code and licence warning. Explicit historical selections require the exact valid installed file; there is no silent substitution. Built-in role selection falls back only to the accurately identified open fonts in the table. The image cache includes immutable historical font bytes, so replacements require a restart and will rotate the disk PNG namespace. The original publisher binaries and current redistribution licence were not verified; the native test uses a distinctly identified open-source fixture. The documentary role setting is based on 1:200,000 and 1:500,000, not a certified 1:50,000 graphic standard.
