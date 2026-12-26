# Attribute formats / Форматы атрибутов

**Карта и стили → выбранный векторный слой → Фильтр отображения.** Добавьте до 8 условий, объедините их «И»/«ИЛИ». В условии или правиле оформления выберите «Преобразованный атрибут», поле источника и тип результата. Для надписи: «Подписи объектов → Преобразовать поле подписи».

| Тип | Что принимается |
| --- | --- |
| Число | Число JSON или числовая строка (точка, необязательный знак/экспонента), конечное значение. Целые идентификаторы не округляются при переполнении. |
| Текст | Строка без управляющих символов, число или логическое значение. Пробелы строк сохраняются при фильтрации; подписи используют существующие правила начертания. |
| Да / нет | true/false, 0/1 или строки true/false, yes/no, 0/1 без учёта регистра. |
| JSON | Необязательный путь внутри уже существующего объекта JSON или JSON-строки до 4096 байт; итоговое значение приводится к выбранному типу. Точный ключ с точкой имеет приоритет над вложенным путём. До 4 частей пути. |

Отсутствующее или некорректное значение преобразуется в NULL. Для сравнения «не равно» добавьте «не пусто (NULL)», если NULL нужно исключить. Для оформления используются ветка NULL или резервное значение, подпись при NULL отсутствует. Обычные атрибуты продолжают работать без преобразования. Подсказки полей локального файла — выборка имён и типов, не полный список; можно указать известное поле вручную.

Фильтр отображения действует на геометрию, значки, подписи и попадания инспектора на карте. Он не меняет чтение исходных данных, права доступа, таблицу исходных атрибутов и самостоятельные фильтры пространственной маски. SQL остаётся параметризованным: преобразования выполняются в нативном рендерере после получения данных, а не через небезопасные SQL CAST; лимиты исходного запроса сохраняются. Смена формата/стиля не требует переимпорта данных. Даты, PostgreSQL HSTORE-строки, извлечение из массивов и пользовательские выражения произвольного кода не поддерживаются на этом этапе.

## English

**Map and styles → selected vector layer → Display filter.** Add up to eight AND/OR conditions. A rule can read an unchanged attribute, zoom, or a parsed attribute with a result type (number, string, boolean) and an optional nested JSON object path. Labels have the same opt-in conversion. Actual JSON objects and JSON text up to 4096 bytes are supported; exact dotted keys win over nested traversal. Invalid or missing values become NULL; use a separate NOT NULL condition when needed. Raw attributes are unchanged. Display filters do not alter source SQL, catalog permissions, independent spatial-mask predicates or the source attribute table. Date parsing, HSTORE text, arrays and arbitrary executable formulas remain unsupported.

Source schemas are discovered for configured PostGIS tables; local file schema hints are bounded samples of field names/types only. Known paths can be entered manually. Preview calculations in the browser are illustrative; native rendering is authoritative.
