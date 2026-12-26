# Компоненты заливки / Polygon fill components

В инспекторе полигонов откройте «Компоненты заливки» и добавьте до четырёх
компонентов. Первый наследует обычный цвет, следующие можно переключать
между сплошной заливкой, линейным градиентом и штриховкой. Измените порядок,
параметры, цвета и прозрачность; примените и сохраните проект. Удаление всех
компонентов возвращает обычную заливку.

The JSON field is optional. Old styles are unchanged. Components are composited
from first (bottom) to last (top), within each polygon, before its stroke.

```json
"polygon_fills": [
  {"kind":"linear","start":[1,0.2,0,1],"end":[0,0.3,1,0.9],"angle":30,"length_px":256},
  {"kind":"hatch","color":[1,1,1,0.5],"spacing":9,"width":1,"angle":45}
]
```

A linear gradient is reflected periodically in the native WebMercator world
pixel grid (angle clockwise from horizontal, length 128–4096 px per transition).
It is not a feature-bbox or per-tile gradient; adjacent tiles share phase.
There are 128 piecewise-constant color levels per transition, premultiplied stop
interpolation, native triangle coverage and bounded clipping work. No shader ABI
or raw vector-cache key changes are needed. Polygon holes stay excluded; normal
strokes remain centered. The legend swatch is qualitative, not an actual map
pixel preview.

The stack cannot be mixed in this version with existing symbol passes,
expression/category fills, spatial masks, image pattern assets, legacy hatch,
or polygon aggregation; invalid combinations are rejected. The new hatch
component can be used repeatedly inside the stack. Points/lines in mixed vector
sources are unchanged. The stack is PNG-only; feature hit-testing is disabled
for this complex paint (not a claim of pixel-aware inspection).
