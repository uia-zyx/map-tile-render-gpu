# Civil cartographic symbol editor — first extension

The supplied 1983 topographic-map reference (1:200,000 and 1:500,000) distinguishes
in-scale geometry and out-of-scale point signs, lists sizes in millimetres rather
than ground metres, uses compound and dashed lines, elevation-label conventions,
and area textures for vegetation/ground types. The following generic civil
options support that design vocabulary. This is not a certified reproduction of
the historical standard, nor a complete symbol catalog. No source artwork is
redistributed.

## Style JSON (optional; omitted by default)

- `casing: {color:[r,g,b,a],width:6}`: total outer width in pixels (0–64, >=
  inner `width`), independent RGBA. Line layer casings are drawn before the
  line interiors so intersections connect. Existing `dash:[on,gap]`
  (0.5–256 px per length) applies to both strokes using the same feature-origin
  phase. Polygon rings get casing plus interior stroke.
- `symbol:{shape:"diamond",anchor:"bottom"}`: circle, square, triangle, or
  diamond; center or bottom. Existing `radius` sets half-width/height and
  `point` sets RGBA. Bottom is the geographic point; shape extends upward.
  Triangle is a simple isosceles marker, not a standardized sign.
- `hatch:{color:[0.24,0.42,0.20,0.45],spacing:9,width:0.9,angle:45}`:
  spacing 2–64 px, width 0.5–8 px and <= spacing, angle 0–180 degrees clockwise
  relative to screen horizontal. World pixel origin defines phase, not tile or
  individual feature. Each stripe is clipped against polygon triangles, including
  holes, and emitted as normal mesh triangles. Fill is drawn first, hatch second,
  boundaries last. GPU and CPU use identical vertices; pattern geometry is
  generated on CPU and rasterized by the selected backend. Per-tile vertex and
  stripe work budgets reject pathological requests instead of stalling.
- Existing label settings and dash phase are retained. The API still accepts the
  old six basic fields and defaults serialize only those fields.

## Physical sizes and scale

For map print authoring at a selected output density, set each style distance
using `px = mm * DPI / 25.4` (the Rust helper `mm_to_px` validates mm and DPI).
For example 0.5 mm is 1.89 px at 96 DPI, or 5.91 px at 300 DPI. For the circle,
divide its intended physical diameter by two to obtain radius. A line casing
width describes the entire width, not two side strips. The current XYZ renderer
outputs fixed 256-pixel tiles, so these numbers remain tile-pixel sizes at each
zoom, not automatic geodesic scale or document DPI. A map at nominal scale
1:N represents N ground millimetres per printed millimetre. Web Mercator ground
resolution depends on latitude; e.g. `156543.033928*cos(latitude)/2^zoom`
metres/pixel for 256-pixel XYZ. Print/export calibration must use actual output
DPI and geographic location. Do not equate exact print scale with an arbitrary
browser zoom. Widths exceeding renderer caps are rejected.

## Example civil design values (original illustrative palette)

Merge these style overrides into individual layers (existing basic fields are
retained). Full ready-to-use example is `config.civil.example.json`.

- Roads: warm cream inner stroke, dark ochre casing.
- Parks/woodland: muted green fill with sparse diagonal green hatch.
- Water: pale blue fill and blue edge.
- Relief: brown contour lines, numeric metres along line at appropriate zoom.
- Settlement points: dark red diamond marker and Cyrillic name.
- Buildings: warm brown fills and edge, no repeating hatch.

## Limits and next steps

The current layer has a single style; different road classifications and
index/intermediate contours require separate filtered layers. This avoids
silently assuming a taxonomy in arbitrary datasets. Multi-symbol area motifs,
offset parallel lines, per-feature rules/scale ranges, advanced joins and
casing topology across independent layers, typographic hierarchy/curved glyph
placement and print-sheet layout are future primitives. Label collision is
within a PNG layer only. Dateline wrapping is not claimed. A map reference
illustrates requirements, not automatic import of official artwork.

Pixel regression checks cover global hatch phase at 0/37/90/135°, polygon
holes, road casing/inner widths and bottom-anchored marker spanning neighboring
XYZ pixels. Geometry rasterization on GPU and CPU uses the same mesh; AA samples
can differ slightly, so backend parity should compare representative interior
pixels and tolerance rather than assume byte-identical geometry.

## Компактные знаки и обновление библиотеки

66 автоматически классифицируемых гражданских точечных SVG
перерисованы в оригинальные плотные силуэты с крупными просветами и
читаемыми штрихами. Идентификаторы, классы объектов, приоритеты, фиксированные
номинальные 10–14px, пороги масштаба и привязка не изменились.
Цветной режим сохраняется, а русская гражданская топография преобразует
цвета чернил в тёмный монохром; светлые внутренние просветы сохраняются.
Масштаб отображения не увеличен. Это оригинальный дизайн, не
сертифицированный исторический каталог.

Новые SVG дают новые content-addressed PNG ID. Старые сохранённые стили
по-прежнему используют старый ID и прежний PNG: файлы не удаляются и не
перезаписываются. Явно установленные библиотеки примеров обновляются
без изменения пользовательских стилей, в том числе при заполненном старом
каталоге. Доверенные оригинальные SVG хранятся в отдельном ограниченном
подкаталоге `.trusted-builtins` своего проекта, с теми же правилами
проверки содержания и запретом symlink. Отдельная квота 128 доверенных
объектов; прежняя квота 128 пользовательских файлов сохранена.
Сторонние загрузки не могут записывать в доверенный подкаталог. Проверка
существующей библиотеки использует неизменившиеся четыре обозначения стилей.
Обычный проект без установленной библиотеки не получает чужие ресурсы.
Дальнейшие массовые обновления при исчерпанной доверенной квоте потребуют
явного решения о хранении прошлых поколений, автоматического удаления нет.
