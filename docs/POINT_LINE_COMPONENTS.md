# Geometric point components and dash sequences

In **Map and styles → Points → Composite marker** add up to eight geometric components. Bottom-to-top list order is paint order. Each component has shape (circle, square, triangle, diamond), independent RGBA, radius 1–32 render px, X/Y offsets ±32 px and clockwise rotation in degrees. Center anchor is unchanged; with the bottom anchor each component's unrotated lower edge is its offset reference. A zero-alpha component draws nothing. Drag is not required: arrow controls reorder components and delete removes one. Remove the last component to return to the original single marker.

The backend draws real triangles on the existing CPU/GPU geometry path, with conservative rotated bounds for source query, point declutter, label anchor, and shared overlays. Independent point assets, automatic marker rules, base outline and expressions cannot be combined with component mode in this first version. MVT and exact point hit testing remain unavailable for this advanced native paint. Layer opacity remains applicable.

In **Lines → Additional line symbology → Custom dash**, choose an even sequence of 2–8 alternating ink/gap lengths (0.5–256 px), and signed phase ±2048 px. Positive phase advances the sequence at the beginning of each source path. The path is not simplified; the phase is based on projected XYZ pixels and complete path length, preserving adjacent tile alignment. Cap/join, zoom width and casing are existing independent controls. Legacy two-value dash is retained and cannot be combined with this mode; road-attribute painting also remains separate. Custom dash applies to line and polygon outlines but does not change underlying geometry. Geographic/virtual tile seams are handled by the existing renderer's world-pixel phase logic, not raster overlays.

Both features are persisted in legacy-compatible optional nested fields:

```json
{
  "symbol": {
    "shape": "circle", "anchor": "center",
    "components": [
      {"shape":"square","radius":12,"color":[1,0,0,1],"offset":[0,0],"angle":45},
      {"shape":"circle","radius":4,"color":[0,0,1,1],"offset":[8,0],"angle":0}
    ]
  },
  "line_options": {"cap":"butt","join":"round","dash_pattern":{"segments":[8,4,2,6],"offset":3}}
}
```

Unit/CI fixtures use deterministic geometry, actual rendered pixels, shared WMS and restart, strict invalid input rejection, project save via Chromium and RU/EN controls. This stage does not yet include arbitrary SVG component stacking, per-component data expressions, along-line symbol repeats, or true geometric parallel offset.
