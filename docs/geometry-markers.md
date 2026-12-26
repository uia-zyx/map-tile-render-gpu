# Geometry markers / Символы на геометрии

**Карта и стили → Линии и границы → Дополнительная символика линий → Символы на геометрии.**
Выберите интервал, начало, конец, вершины или внутреннюю точку полигона.
Для интервала задайте шаг и фазу в пикселях. Ориентация — по экрану,
вдоль касательной (локальная ось X), либо поперёк линии. Порядок,
цвет, радиус, поворот и смещения компонентов независимы; активный диапазон
зума не меняет исходные данные. Внутренний знак использует проверенную
внутреннюю точку полигона, включая обработку отверстий, только по экрану.

**Map and styles → Lines and boundaries → Advanced line symbology → Geometry markers.**
Place markers at intervals, the source path's start/end, vertices or inside
polygon parts. Interval phase is the first offset modulo spacing, measured
along the complete returned source path, not a clipped tile. Tangent aligns
the local X axis with source direction; perpendicular adds 90°.
Component shapes, offsets, colors and rotation reuse the existing geometric
marker stack. Closed-ring vertices omit the duplicate closing vertex; each
native geometry part/ring has its own phase. Interior placement uses the
renderer’s existing validated filled-interior point, not the bounding-box
center. Marker component extents may extend beyond the polygon itself.

Example optional style fragment (original generic shape):

```json
{
  "line_options": {
    "markers": {
      "placement": "interval",
      "orientation": "tangent",
      "spacing_px": 32,
      "phase_px": 8,
      "min_zoom": 12,
      "max_zoom": 22,
      "components": [
        {"shape":"diamond","radius":5,"color":[0.12,0.13,0.14,1],"offset":[0,0],"angle":0}
      ]
    }
  }
}
```

The native geometry pass reuses the already selected source and its
feature visibility rules: one source read, no extra table or query.
The renderer expands the source search by the actual component extent,
then enumerates only nearby anchors using global world-pixel distance.
Legacy styles omit this optional field; server-only marker styles fall back
to PNG rather than a silently incomplete MVT preview.
Limits: 1–8 geometric components, 8–512 px interval, ±2048 px phase,
z0–22, 4096 visible/padded anchors and 4M scanned segments per layer/viewport,
existing overall vertex limit. Bound violations are explicit render errors,
not partial silently truncated marker arrangements. Road-network grouping,
spatial masks and explicit building aggregation are not combined with this
first geometry marker implementation. Image/SVG assets are not yet along-line
components. The shared native vertex path supports CPU/GPU rendering; native
verification uses CPU, not untested physical GPU claims.
