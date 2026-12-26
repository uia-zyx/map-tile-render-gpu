# Проходы символов / Ordered symbol passes

Studio: **Карта и стили → выбранный линейный или полигональный слой → Проходы символов**. Одна кнопка открывает диалог. Добавьте, выберите, перемещайте и редактируйте до восьми проходов; закройте диалог, нажмите обычную кнопку применения стиля и сохраните проект. Пример дороги: чёрная линия шириной 12 px, поверх неё белая линия 6 px. Сначала сервер рисует все чёрные линии, затем все белые линии, поэтому места пересечения не разрываются. На каждый проход доступен цвет из палитры проекта.

**Native JSON** (opt-in field on the existing Style; omitted styles render exactly as before):

```json
{
  "fill": [0,0,0,0],
  "stroke": [0,0,0,1],
  "width": 12,
  "symbol_passes": [
    {"title":"Casing","min_zoom":0,"max_zoom":22,"mode":"all","conditions":[],
      "fill":[0,0,0,0],"stroke":[0,0,0,1],"width":12},
    {"title":"Center","min_zoom":3,"max_zoom":22,"mode":"any",
      "conditions":[{"input":{"kind":"field","field":"tags.highway"},"op":"eq","value":"primary"},
                    {"input":{"kind":"field","field":"speed"},"op":"gte","value":30}],
      "fill":[0,0,0,0],"stroke":[1,1,1,1],"width":6}
  ]
}
```

- All passes are evaluated against the same indexed feature set, in array order from bottom to top. Each pass applies to all of its matching features before the next pass starts; no first-match suppression, implicit base geometry, or nested rule execution. Labels remain the original independent layer overlay, not duplicated per pass. Geometry that matches no pass is not painted; labels retain their existing independent rules.
- Each pass has its own inclusive native source zoom range, RGBA fill and stroke, width 0–64 px, optional dash pair 0.5–256 px. The WMS native sample zoom selects passes; this is not physical paper millimetre styling or a WMS nominal-scale rule.
- The existing typed condition evaluator is shared with style expressions: exact literal dotted field keys precede lookup in nested JSON objects; scalar comparisons are type-aware, ordered comparisons support validated numeric strings, explicit null operators are available. `all` = AND, `any` = OR, `none` = NOT any. Missing fields are not equal to strings; `none` negates the actual condition truth values. Use explicit null tests to control missing attributes. Empty conditions mean all objects and require `all`.
- At most 8 passes, 8 conditions each, 12 KiB serialized rule arrays, 100,000 queried candidate parts, 12 million coordinate visits per tile, existing mesh vertex budget. Invalid schema and combinations are rejected. No raw SQL/script expressions.
- Native PNG/XYZ, composite, WMS and compatible CPU metatiles share the geometry path. For large unsaved styles use the single composite POST preview; the existing individual tile URL override limit is 4 KiB. MVT and geometry hit-testing are explicitly ineligible for these styles; the original attribute table remains available.
- Line and polygon sources only; source geometry containing point parts is rejected. Expressions, thematic base fill, masks/pattern, casing, hatch, advanced road or point options and building aggregation cannot be mixed with passes. Rule paint replaces base geometry paint; the base paint is preserved for explicit return to ordinary styling. Generalization visibility and ordinary line/polygon simplification remain, but implicit building grouping is not used in pass mode.
- Shared styles, copied palette swatches, project history and rollback retain the ordered typed array. The editor disables basic paint and expression controls when passes are active. The server validates all materialized linked style snapshots; do not link a pass style to a point or raster source.
- Future stages: point passes, richer symbol geometry, mask/pattern combination, physical sizing and scale denominators, advanced label placement, additional field coercions and date/array predicates, interoperable style-format conversion, undo/redo and compare.
