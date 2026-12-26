# Исторические картографические шрифты / Historical cartographic fonts

## Автоматическая подготовка (рекомендуется)

Из корня репозитория запустите в Windows `prepare-assets.cmd` (двойной щелчок) или в Linux/WSL `./prepare-assets.sh`. Эквивалент без Python на хосте, только Docker Desktop:

```powershell
docker compose -f tools/compose.assets.yml run --rm --build prepare-assets
```

Это отдельная одноразовая подготовка **examples/store**. Для основного приложения добавьте `--scope root`, для обоих хранилищ `--scope both` после имени сервиса. Из `examples` используйте `-f ../tools/compose.assets.yml`. Утилита сама получает официальный ZIP, проверяет его точный SHA-256, статически извлекает только девять оригинальных TTF через `innoextract`, сравнивает каждый SHA-256, копирует только отсутствующие файлы и сохраняет оригинальное уведомление, ссылку правообладателя и контрольные суммы. Windows `Setup.exe` не запускается и не сохраняется в хранилище. Изменённый или пользовательский файл не заменяется; помощник сообщает путь и завершится кодом 2, сохранив всё уже проверенное. При повторном запуске установленный комплект проверяется без скачивания. Новый выпуск с иной контрольной суммой не принимается автоматически.

В `store/style/builtin-library` также размещается одна копия исходного каталога проекта (84 оригинальных SVG, manifest, четыре статических шаблона, исторический каталог и README), доступная для редактирования/ручного импорта через UI. Встроенный серверный каталог по-прежнему поставляется в бинарном файле; при создании пресета сам сервер подготавливает нужные нормализованные знаки своего проекта. Эти исходники не занимают квоту хранилища загруженных PNG. **Без геоданных карта не создаётся:** PBF, DEM и снимки остаются вашими источниками в `store/vector` и `store/raster`, а импорт и рельеф работают отдельным штатным процессом. Helper не загружает чужой регион, не дублирует данные или БД, не изменяет существующие проекты.

Если сеть недоступна, `--without-fonts` подготовит только встроенные стили и SVG без обращений к сети (Docker image build может один раз получить системный образ/пакеты). Для офлайн-установки поместите **оригинальный ZIP производителя** в `examples/store/style/TopoFonts-original.zip` и добавьте `--archive /app/examples/store/style/TopoFonts-original.zip` к команде. Это должен быть архив с SHA-256 из документа, не перепакованный TTF-архив. Никаких зеркал либо скрытой загрузки при обычном старте renderer нет. После подготовки перезапустите renderer, а старому сохранённому проекту выберите нужное начертание явно или создайте новый пресет; пользовательские стили не переписываются.

## Ручная установка (альтернативный путь)

Движок умеет использовать девять локальных точных начертаний из каталога КБ «Панорама». Файлы шрифтов **не входят** в репозиторий и Docker-образ. Оператор отвечает за получение оригинальных файлов у правообладателя и соблюдение условий их лицензии. Указание семейства в проекте не скачивает и не устанавливает файл.

1. Официальное описание и список файлов: <https://gisinfo.ru/products/rulfonts.htm>. Официальный пакет: <https://gisinfo.ru/download/?id=97>. Извлеките файлы из официального комплекта либо скопируйте их из уже законно установленного набора шрифтов. Не запускайте незнакомые установщики.
2. Создайте `store/style/fonts/historical` рядом с корневым `compose.yml`, либо `examples/store/style/fonts/historical` для запуска примера. Поместите туда файлы с исходными именами из таблицы, без переименования посторонних шрифтов. Существующее read-only подключение `store/style` достаточно; отдельный том не требуется. Эти файлы игнорируются Git и Docker build context.
3. Перезапустите renderer. Для локального запуска вне Docker можно указать каталог администратором в `MAP_HISTORICAL_FONT_DIR`. Браузер/проект не может задать путь или URL шрифта. Поддерживаются только файлы до 4 МиБ с валидными контурами базовых русских, латинских букв и цифр. Ошибочные, отсутствующие или неподдерживаемые начертания не появляются в каталоге. Вариант начертания фиксирован, без искусственного наклона/утолщения.
4. Выберите шрифт в «Карта и стили → Подписи → Шрифт и начертание», либо заново примените соответствующий исторически вдохновлённый стиль. В библиотеке видны код локального файла, встроенное имя фактического шрифта (если оно прочитано), имя файла и предупреждение о лицензии; образец PNG рисует собственный серверный движок.

Файлы фиксируются в памяти до перезапуска, их байты входят в ключ дискового кэша готовых изображений. Замена файлов требует перезапуска. Явно выбранный и сохранённый локальный шрифт без соответствующего файла не подменяется незаметно. Только при выборе роли пресета, когда оригинальный файл отсутствует, некорректен или его контрольная сумма не совпадает с проверенным выпуском 1.1.9, используется указанное ниже обычное свободное начертание; его настоящее название и код сохраняются в стиле.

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

Источник назначения: предоставленное издание условных знаков для 1:200 000 и 1:500 000, PDF стр. 26–30 и 41, таблицы 21–25. Это **не подтверждение** размеров или полного соответствия условным знакам масштаба 1:50 000. Крупные населённые пункты, малые города вместе с деревнями/посёлками (единое начертание Т-132) и местности разделяются на три непересекающиеся группы подписей, чтобы уложиться в ограничение WMS/XYZ в 32 слоя; отметки высот и подписи горизонталей используют числовое начертание. Отдельная роль станций Д-231 остаётся доступной вручную: без выделенного слоя станций она не применяется ко всем точкам или линиям железных дорог. Шрифты 1/2 для одних цифр и другие семейства, которые не обеспечивают обязательные базовые кириллицу/латиницу, здесь не заявлены как полноценные текстовые начертания.

Официальное сообщение 25.04.2013 упоминает свободную лицензию для тогдашнего набора: <https://www.gisinfo.net/php/new/news.htm?year=2013>. Сообщение 27.02.2024 описывает версию шрифтов 3.1: <https://www.gisinfo.net/php/new/news.htm?year=2024>. На официальной странице состава шрифтов на момент проверки (26 декабря 2026 года) указано: «Топографические шрифты могут использоваться без ограничений с указанием ссылки на данную страницу» — <https://gisinfo.ru/products/rulfonts.htm>.

Получен оригинальный ZIP TopoFonts 1.1.9; SHA-256 `bfb8523efcd469e0b1a87a648f2417ef13d4d77a3399522e40d35b924eb052cb`. Из него статически извлечены девять TTF с помощью [innoextract](https://constexpr.org/innoextract/) 1.9 без запуска Setup.exe. У всех девяти внутренние версия `5.1, august 19, 2026` и copyright Panorama Group, OS/2 fsType=0, присутствуют требуемые базовые латинские/русские буквы и цифры. Отдельное разрешение на распространение оригинальных бинарных файлов в стороннем репозитории в комплекте не найдено; файлы не входят в код. Никакие дополнительные Univers-файлы не извлекаются и не используются.

Точная проверка оригинального выпуска осуществляется по SHA-256:

| Файл | SHA-256 |
|---|---|
| `Bm431.ttf` | `39263deac2728a26783581da0e6694c252df6fbd18c09085bc8f9c9434f87355` |
| `Ch122.ttf` | `44daf50dafc7a4598a0a083d4f99ee68c15ede3307a117061cec4164d6af06ec` |
| `D231.ttf` | `88704c6b4f14d54e3af42cb19dd53803d09d6b70617cb5c6897057849a387208` |
| `D431.ttf` | `941a0d6c8ce53ea5477b07a655e67f10519f313186a84f6296e5cb83962eb428` |
| `D432.ttf` | `b51501d7354f62197082c4e227fcb6eda552814b732c5648ce2fe18d5343221c` |
| `Do431.ttf` | `88e8c81780c7d5812eb7a47c873348c32e8d2abe4648171c5adb1258d610cce9` |
| `P131.ttf` | `c05feae45f64263187c088996c2f38de30c08b1371e644a615722e8aa4e532db` |
| `P152.ttf` | `fedbeaedbdeeaf91e1c5c04d2471f300c029be328361b3a17002b4b58b4ca292` |
| `T132.ttf` | `0914db33fff9c244b6ce5c4311cf50b9d797e85d4cccab15ad5b941580ce8461` |

Если файл совпадает, библиотека показывает проверенный выпуск `TopoFonts 1.1.9 / 5.1` со ссылкой правообладателя и роль пресета может выбрать его автоматически. Другой корректный локальный файл доступен вручную, но не маркируется как проверенный выпуск и не выбирается автоматически вместо оригинала. Проверка нативного чтения в CI использует отдельно помеченный открытый тестовый шрифт, не выдаваемый за оригинал. Не заявляется полная поддержка всех мировых письменностей.

## English quick start

Obtain the original files legally from the publisher. Place them with the listed basenames in `store/style/fonts/historical` or `examples/store/style/fonts/historical`; restart the renderer. The existing read-only style store mount is sufficient. Native server operators can instead set `MAP_HISTORICAL_FONT_DIR`. The ordinary renderer never downloads files; the explicitly invoked asset helper can acquire the pinned official release. Original fonts are excluded from Git and Docker build context. Valid installed faces are shown in the label font catalogue, with the actual internal face name when available, file code and licence warning. Explicit historical selections require the exact valid installed file; there is no silent substitution. Built-in role selection falls back only to the accurately identified open fonts in the table. The image cache includes immutable historical font bytes, so replacements require a restart and will rotate the disk PNG namespace. The official release 1.1.9 archive (font version 5.1) was downloaded and nine TTFs statically inspected; exact SHA-256 is required for automatically choosing verified historical roles. The publisher permits unrestricted use with a source link. No explicit third-party redistribution grant was found in the archive, so binaries are not committed; the CI native test uses a distinctly identified open-source fixture. The documentary role setting is based on 1:200,000 and 1:500,000, not a certified 1:50,000 graphic standard.

### Проверка реальных файлов движком / Native verification of the private package

Для проверки локально установленного оригинального набора на Linux:

```sh
MAP_TEST_VERIFIED_HISTORICAL_FONTS=1 MAP_HISTORICAL_FONT_DIR="$PWD/store/style/fonts/historical" cargo test --locked --test historical_fonts actual_publisher_files_are_verified_when_operator_provides_release
```

This explicit opt-in test expects all nine private original files, verifies their catalog release and actual 384×48 renderer glyph previews, and checks every historical role. It is not enabled in the ordinary CI run and does not download assets.
