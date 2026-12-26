# Raster appearance / Оформление растра

In **Map & styles → select raster → Properties → Raster appearance**, a project layer can override the source RGB representation, fixed black/white range, gamma, and an exact transparent output color. Reset removes the project override. JSON root layers and project layer nodes use the independent optional `raster_display` object; existing documents have identical defaults.

В **Карте и стилях → выбрать растр → Свойства → Оформление растра** доступны выбор каналов, фиксированные точки чёрного/белого, гамма, прозрачный цвет и восстановление настроек источника.

```json
{"raster_display":{"bands":[3,2,1],"black":0,"white":10000,"gamma":1.2,"transparent_rgb":[0,0,0]}}
```

- Missing `bands` uses the ordinary GDAL PNG display; `black`/`white` are display values 0–255. With `bands`, values are the raw samples of selected 1-based data bands, fixed across the map; the common range maps/clamps to Byte before gamma. Repeat one band for grayscale. Data bands 1–64; absent, alpha and palette-indexed selections are rejected and diagnosed. Automatic mode preserves native palette handling. This is not a categorical renderer or automatic per-tile histogram equalization.
- Gamma 0.1–10, 1 means unchanged, >1 lightens. A transparent RGB color is an exact match after stretch/gamma; native warped alpha/NoData is never increased. Source alpha is copied through GDAL’s warped mask. Fixed mapping avoids tile-local histogram discontinuity. Hillshade has its own existing lighting controls, separate from imagery.
- The raw warp key is unchanged by display settings, while the derived PNG key includes the display configuration; project activation updates the layer render revision. No duplicate data, new databases, migrations or indexes. The existing strict WMS/export paths reject unavailable bands; interactive composite can show working layers with a typed diagnostic.

Гамма 1 — без изменения, >1 — осветление; фиксированные значения чёрного/белого применяются одинаково на всех тайлах. NoData исходника сохраняется; прозрачный цвет сравнивается с конечным RGB. Автоматические статистические гистограммы и классификация значений пока не добавлены. В режиме выбранных каналов недоступный номер канала отмечается как ошибка источника.
