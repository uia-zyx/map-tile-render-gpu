# Hybrid print PDF / Гибридный печатный PDF

The existing framed sheet endpoint continues to return PNG by default.
If `GET /exports/sheets/capabilities` advertises `formats: ["png","pdf"]`,
set `"format":"pdf"` in the same validated plan and export request.
The optional `"legend_page":true` adds a second page with saved-layer
representative swatches. It is not a complete classified symbol legend.
The first page is unchanged in physical scale or projected map extent.
Project-scoped endpoints accept these fields as well.

PDF is **hybrid**, not a vector-feature interchange format: the actual
saved-project native composite is reprojected by GDAL and embedded at the
confirmed raster DPI as bounded lossless image strips. The frame, grid,
orientation diagram, scale bar, marginal text and second-page swatches
are drawn as PDF paths and embedded searchable text. Print at actual size
(100%, no Fit to page); square page size in PDF points is
`72 * pixels / actual_dpi`. The current 1,000–10,000px, 96–600 requested
DPI, native tile, output, timeout and concurrent export limits remain in
effect. Indexed series may use the lower actual DPI confirmed by the plan.
The PDF metadata includes the selected projection, projected bounds, scale,
attribution and effective DPI; it does not invent survey metadata.

The optional PDF backend uses system Python Cairo with PDF support
(`python3-cairo` on Debian/Ubuntu). PDF is not advertised when the backend
is missing; PNG continues to work independently. Native geometry/labels
inside the map are rasterized and are not selectable; full vector-feature
export and a freely arranged print layout editor are future increments.

В Studio выберите «Листы и экспорт» → «Картографический лист» → «Формат
файла листа» → PDF. Сервер заново подтверждает параметры листа. PDF —
гибридный: векторная рамка, сетка и текст, фактическое растровое
изображение карты. Печатать в масштабе 100%. Дополнительная страница
содержит условные образцы сохранённых слоёв, а не исчерпывающую легенду.
Старый PNG остаётся доступен без изменения формата запроса.
