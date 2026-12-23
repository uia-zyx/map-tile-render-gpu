# Civil point image symbols

The existing immutable project asset store accepts safe static SVG, PNG/JPEG, normalizing all uploads to a bounded PNG (max 256×256px). The `point_asset` style references a stored SHA-256 asset ID, never a URL, XML string or filesystem path. It overrides only the primitive point shape/radius/color; lines, polygons and labels continue to work. Without it, the old primitive markers are unchanged.

```json
{"point_asset":{"asset_id":"<64 lower-case hex characters returned by POST /patterns>","size":24,"unit":"px","dpi":96,"anchor":"bottom","angle":30,"opacity":1}}
```

The longer source edge is `size` (px or mm; mm uses explicit `dpi` conversion), output 2–128 px, preserved aspect ratio. Rotation is clockwise about the source anchor (center or bottom center). The size is fixed per XYZ rendering zoom and the WMS mosaic may resample it; this is not physical monitor calibration. Point image assets remain CPU-composited with premultiplied-alpha interpolation after the selected CPU/GPU geometry and before final label paint. Bounds are clipped in global-pixel coordinates; a seam never resizes the icon independently. The same renderer runs XYZ/WMS/ZIP. A missing/invalid asset or disabled store is an explicit error, not a primitive substitute. The existing bounded normalized asset cache is reused; no unbounded atlas, no second decoded-image cache. A 4M pixel-sample tile cap and existing geometry/feature/collision caps bound dense cases.

The marker's exact image aspect/rotated extent and anchor are used in optional `point_declutter` symbol/text-bundle selection. Its source query halo expands to account for the longer extent; its label starts above the actual top of the rotated image. Existing independent layer visibility limitations apply. Image opacity 0 suppresses the image but preserves enabled text; it does not change source data.

In the point inspector use **Загрузить / нарисовать условный знак**, safe existing asset ID, px/mm, anchoring, angle and opacity. Uploaded assets stay in the currently selected project scope when project-prefixed pattern routes are used. Renderer support does not by itself install a built-in civil icon manifest: the library files must be uploaded/normalized first, or a separately implemented preset loader must do so. No military symbology is included here.
