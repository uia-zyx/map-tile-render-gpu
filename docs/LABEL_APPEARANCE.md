# Composed label appearance / Составное оформление подписей

In Studio open the layer's **Object labels → Composed label and appearance**
section. Up to two additional attribute lines can be added; each has its own field,
optional typed conversion/JSON path and suffix. Missing/invalid values omit that
line; the whole composed text is bounded to 96 Unicode characters. Text uses the
same allowlisted font, color and halo for all lines.

- Background: RGBA rectangular plate with 0–8 logical pixel additional padding.
- Offset: screen-grid X/Y displacement −32…32 px; positive X right, positive Y down.
- Rotation: −180…180 degrees clockwise in the screen grid. On line labels this
  angle is added to the existing tangent; no change to the line anchor/repeat rule.
- Optional numeric size field (8–32 px) and rotation field (−180…180 degrees):
  a finite, in-range numeric or numeric-string attribute replaces the layer's
  fixed value. Missing, invalid and out-of-range values fall back to the fixed
  value. Literal/nested field resolution is shared with style expressions.
- Maximum layout 384 × 192 pixels for multiline (384 × 64 for single line);
  overbudget strings are omitted consistently rather than clipped.

Example label extension:

```json
{
  "field": "name",
  "extra_lines": [{"field": "height", "field_format": "number", "suffix": " m"}],
  "background": {"color": [1, 1, 1, 0.9], "padding": 3},
  "offset_px": [4, -2],
  "angle_deg": 0,
  "size_field": "label_size",
  "angle_field": "bearing"
}
```

All defaults are absent from old JSON; old single-line output remains on its
existing exact glyph layout path. Collision and painting share the same world
pixel bounding box, including rotation/background/displacement. Extended label
appearance widens its spatial query halo to cover collision neighbors; legacy
styles retain their existing query bounds. Label masks are cached
by both text and resolved size. Both CPU/GPU geometry use this CPU label pass.
This stage does not implement curved glyph-by-glyph text, arbitrary HTML,
parallel alternative placements, text per-line font/style or rule-tree text
expressions.
