# Рисуемые слои / Editable drawings

На карте активного проекта откройте «Новый рисуемый слой», задайте имя и
выберите точку, линию или произвольный полигон. Выбранный рисуемый слой
даёт кнопку «Рисовать»; создайте геометрию прямо на карте. Двойной щелчок
завершает линию/полигон, Backspace удаляет последнюю вершину незавершённого
рисунка, Esc отменяет его. Название и примечание сохраняются с объектом.
Стили редактируются в том же инспекторе слоёв, как и для остальных векторов.

`<MAP_PROJECTS_DIR>/<project>/drawings.gpkg` — собственный настоящий
GeoPackage EPSG:4326 (SQLite), по одной пространственной таблице на слой.
Имя таблицы формируется из идентификатора, не из пользовательского SQL.
Рисование не изменяет внешние PostGIS и загруженные файлы. Сохранённые
геометрии считываются нативным PNG/WMS рендером по неизменяемой ревизии
данных. Смена данных или стиля меняет ревизию проекта и namespace
кэша. При конфликте 409 обновите проект; повтор той же подготовленной
геометрии после сбоя активации идемпотентен. Старые ревизии доступны
для рендера в истории, добавление из устаревшей ревизии отклоняется.
Лимиты: 32 рисуемых слоя на проект, 500 объектов на слой, 5000 вершин
на объект и 350 КБ геометрий/атрибутов на слой. Существующие данные не
удаляются. Не редактируйте управляемый пакет параллельно внешним редактором.

**Локальные дополнения.** Выберите подходящий существующий слой и нажмите
значок «Добавить объекты». Исходный слой и подключение остаются прежними;
добавленные объекты (`name`, `note`) хранятся в отдельной управляемой таблице
того же `drawings.gpkg` и рисуются вместе с исходными объектами с одним стилем.
Поддерживаются однородные точки/линии/полигоны в разрешённом каталоге PostGIS
или векторном слое сервера. Фильтры SQL/слоя/группы и пространственные маски
для таких дополнений сейчас блокируются, а не игнорируются. XYZ/PNG и WMS
используют объединённую сцену; отдельные MVT и таблица атрибутов гибридного
PostGIS пока недоступны, геометрический выбор учитывает обе части.
Исходные данные не изменяются; исходный слой можно удалить из проекта,
управляемые дополнения остаются доступны через историю ревизий.

Правка/удаление сохранённых объектов, дуги,
сплайны, свободное рисование, параметрические фигуры, топологические
операции, привязки и точные размеры ещё не реализованы.

**English:** Create an editable point, line or polygon layer directly from
the map toolbar. Draw in place, enter a name/note, double-click to finish a
line/polygon, Backspace removes the last sketch vertex, Escape cancels.
Use the normal style inspector. Features live in the project's managed
GeoPackage (EPSG:4326). Rendering and cache key use immutable data versions;
stale edits are rejected, identical prepared append is retryable. External
sources stay read-only. Select an eligible homogeneous configured vector or
catalog PostGIS layer and choose **Add features**; local additions are merged
before the same layer styling, PNG/WMS and collision handling. Source, layer and
group SQL filters and masks are explicitly rejected for hosted additions; no
separate MVT or dynamic hybrid attribute pagination yet. Base feature
modification/deletion and advanced shape/topology/precision tools remain out
of scope.
