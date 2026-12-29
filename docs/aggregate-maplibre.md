# Aggregate vector preview (MapLibre GL)

The map toolbar supports an opt-in single composite PBF source and a downloaded MapLibre Style Spec JSON. It uses saved layer IDs/visibility/filter/scale rules and basic polygon fill, line and point paint. Unsupported visible native profiles remain explicitly blocked; use **PNG** to preserve the complete native rendering pipeline. This is not a blanket Mapnik or Mapbox style compatibility claim.

## XYZ zoom convention

RustMap native PNG tiles and OpenLayers use a 256 CSS-pixel XYZ tile. MapLibre camera zoom uses a 512 CSS-pixel reference tile. The exported JSON embeds a stable TileJSON 3.0 source URL containing the absolute server PBF URL template and `tileSize: 256`, understood by the pinned MapLibre GL JS 6.23.1 TileJSON loader. In MapLibre clients set camera zoom to **RustMap XYZ zoom − 1**; the UI converts this automatically both ways. At equal viewport and center the source requests the same XYZ z/x/y as the native PNG mode, including z14, z18 and z22. Style layer min/max zooms use the corresponding MapLibre camera convention, while the endpoint applies saved source selection at the real native XYZ z. The style metadata records the offset and tile size.

TileJSON is self-contained in the downloaded style, so no additional network TileJSON lookup is required. The style points to the same authorized renderer and must be opened where its URLs are reachable and allowed by access policy. Other third-party clients that do not honor MapLibre's TileJSON tileSize extension are not tested for matching scale. Pixel-perfect antialiasing and advanced native styling are not asserted; tests compare actual visible basic paint and spatial pixel overlap.

The `rev` query parameter is only the bounded client refresh identity; it does not change server SQL, source permissions, geometry or cache authority. Paint-only edits retain the same vector source until the saved project revision changes.
