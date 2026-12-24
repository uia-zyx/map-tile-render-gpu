# Custom polygon fill patterns

`Style.pattern` refers to an immutable local symbol, independently of basic
fill and stroke, like MapServer SYMBOL resources and STYLE parameters:

```json
{"pattern":{"asset_id":"<64 lower-case hex characters>","size":20,"gap":6,"angle":37,"opacity":0.8}}
```

The `size` (2–128 px) is the longer edge of the source; aspect is retained.
`gap` (0–128 px) adds space between repeats on both axes; `angle` (0–360°)
is clockwise and opacity is 0–1. All units use the XYZ render pixels. A
malformed style is rejected. The underlying ordinary polygon fill remains,
including alpha; use transparent fill for isolated symbols. Hatched and
stroked outlines, points, and labels continue to render above the pattern.

## Studio and HTTP

The server advertises `style_features.pattern` in `/healthz`. For a
polygon layer, open the pattern editor and draw circles, rectangles, lines or
freehand paths with the pointer. Or import SVG/PNG/JPEG. Save/check the file,
review the normalized PNG, then choose the symbol, adjust the size, interval,
angle and opacity, and **Apply** the draft style. The normal XYZ style query
and styled XYZ export use its short asset id. WMS uses the saved active
project style (or the operator configuration in legacy mode), not an
arbitrary unsaved UI style override sent to the WMS protocol.

`POST /patterns` takes a raw image body with Content-Type `image/svg+xml`,
`image/png`, or `image/jpeg`. It returns `{asset_id,width,height}`. `GET
/patterns/{asset_id}` returns the normalized PNG only. Images are never
served as raw SVG. Upload is at most 512 KiB, raster dimensions at most
256×256 px, SVG input at most 64 KiB, no more than 128 elements and bounded
numeric/attribute lengths. SVG subset: SVG namespace, groups, paths,
rectangles, circles, ellipses, polylines, polygons, lines, solid colors,
opacity and limited transforms. External/embedded images, hrefs, arbitrary
CSS, script, animation, entities/DOCTYPE, text/fonts, filter effects and
foreign markup are deliberately unsupported; flatten such artwork to PNG.
The SVG path parser and rasterizer are usvg/resvg with default features off.

Standalone operator can set `MAP_PATTERNS_DIR` to a private writable
folder. Main Compose enables a dedicated hidden demo folder under the
persistent host `projects` mount. Store cap: 128 immutable normalized PNG
files, one concurrent upload; duplicate normalized symbols share an id.
Storage path is server-selected, content-addressed, atomic, and refuses
symlink asset files. Each active project instantiates a separate scoped
`PatternStore`; use `POST /api/projects/{slug}/patterns` and
`GET /api/projects/{slug}/patterns/{asset_id}`. An asset is available only when its ID exists in the selected project’s
own store; an upload into another project or the global demo grants no access. Assets may also
be used in the point-image symbolizer. The four compatible Monaco presets
install an original library of 56 normalized symbols; `GET
/api/projects/{slug}/builtin-symbols` lists the installed built-ins for that
project. No cross-project cache or paths. The old `/patterns` routes remain
the independent legacy demo scope. This is not access control between
untrusted tenants: serve on loopback or trusted authorized networks and use
authentication if exposed.

## Renderer

One CPU polygon coverage pass uses the existing clipped earcut triangles,
so geometry holes remain empty. A static CPU texture compositor samples
with the world-pixel origin, not feature/tile-local coordinates. Base fill
and texture are composited once per polygon-layer coverage union, then
existing independent CPU or wgpu triangles are rendered above it and text
is composited last. The pattern fill is **not a GPU shader yet**; no hardware
performance claim. For patterned buildings aggregation is disabled, and
interleaving of overlapping mixed polygon/line features follows the explicit
layer order (union fill below lines) rather than per-feature overdraw.
Same `App::tile` path serves XYZ, configured WMS and archive tiles.

Next: texture atlas + sampled wgpu fill pipeline, richer style asset browser and
editing existing source vectors, preserve designer SVG as sanitized typed
geometry for repeated editing, support additional safe SVG primitives,
project-level export/import and administrative quota cleanup. The present
immutable asset design intentionally retains normalized raster only.

Optional end-to-end verification (Python Pillow and Playwright installed,
local Chromium available): build the Rust application and React distribution,
then run `python tests/pattern_smoke.py`. It exercises actual HTTP upload,
React drawing/JPEG import at desktop/mobile sizes, PNG requests, adjacent
XYZ/WMS visual RGBA parity, archive bytes and GPU-selected real point geometry
with pattern coverage. `PATTERN_SKIP_UI=1` runs just the API portion;
`REQUIRE_GPU=1` makes unavailable GPU/backend a failure. Physical hardware
acceleration must be verified separately; software Vulkan is not hardware GPU.

## Нативный редактор SVG

Окно «Редактор узора» используется и для точечных знаков, и для
повторяющихся заливок. Вкладка «Нарисовать» поддерживает круг,
эллипс, прямоугольник, линию, свободный контур; отдельные цвета
заливки и контура, толщину. Инструмент «Выбрать / переместить»
позволяет перетащить существующую фигуру. У выбранной фигуры
есть ручки изменения размера от центра и поворота, а также
числовые параметры. Фигуры можно выбирать из списка, менять
порядок относительно других, дублировать и удалять. История
отмены/повтора ограничена 32 состояниями; есть сетка, привязка
к сетке, увеличение 100–200% и отдельный предпросмотр.
Поддерживаются мышь, сенсор и клавиши: стрелки, Delete,
Ctrl/⌘+Z, Ctrl/⌘+Shift+Z.

«Скачать SVG» сохраняет редактируемый набор на устройстве.
«Открыть редактируемый SVG» принимает только собственный
простой поднабор статических элементов 64×64, чисел, hex-цветов,
контуров и поворотов; содержимое разбирается в типизированные
фигуры и не вставляется в DOM. Произвольный безопасный
статический SVG, PNG/JPEG остаётся доступен во вкладке загрузки,
но не обещается обратное редактирование сложных SVG (группы,
градиенты, текст, кривые, внешние ссылки, CSS и т.д.).
Предел: 64 фигуры, 180 точек на контур, 1536 точек во всём
рисунке, 64 КиБ исходного SVG. Сервер по-прежнему проверяет
и нормализует PNG до 256×256; только после успешной проверки
пользователь выбирает символ для стиля. PNG ID и уже сохранённые
стили не меняются при работе редактора.
