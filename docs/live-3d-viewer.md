# Experimental live 3D viewer

Select **3D-тайлы → Live 3D**. Unlike the independent server PNG mode, the client displays actual geometry from a bounded local tile with freely rotating/zooming camera. Select the location in the ordinary map or PNG mode first; arrow buttons load adjacent XYZ regions. The optional Three.js ES module is lazy-loaded from the installed package, with no external CDN, map subscription, or API key. The server retains the same source authorization, saved style selection and work admission as the experimental PNG renderer.

Endpoints (root or prefix `/api/projects/<slug>`):

- `GET /scene3d/{z}/{x}/{y}/model.glb?fallback_height=10&layers=...`
- `GET /scene3d/{z}/{x}/{y}/tileset.json?fallback_height=10&layers=...`

Zoom 11–22. One XYZ tile per request; 900,000 vertex cap. The export clips triangles against the tile's geographic extent, transforms vertices to WGS84 ECEF and local ENU metres; glTF positions use Y-up with X east / Z south. The OGC 3D Tiles 1.1 leaf provides ENU-to-ECEF transform and bounding box; its content URI includes a hash of the exact GLB and refuses stale content. GLB itself contains positions, per-face normals, linear vertex colors and neutral PBR material; no baked shadow triangles. Public viewer access is forbidden. This prototype does not write a second vector cache.

Compatibility: the JSON + GLB follows open 3D Tiles 1.1 / glTF 2.0 format, intended for standards-compatible viewers, including SDKs like Cesium and ArcGIS where the specific 3D Tiles implementation supports this leaf. No proprietary ArcGIS library is included or tested; MapLibre is preserved for 2D and vector maps. Live view currently has tile-by-tile area navigation, not a streaming globe or hierarchical LOD tree. Client materials are intentionally simple and do not claim parity with server textured/sensor PNG effects. Terrain and model integration depend on the source mesh generation used by both routes; no independent elevation raster is fabricated in this exporter, and orthometric DEM elevations need an explicit vertical-datum transform for ellipsoidal absolute height. GeoJSON/SQL geometry remains subject to existing source support and filters. Saved style required; per-layer unsaved style edits are not silently rendered by the server.
