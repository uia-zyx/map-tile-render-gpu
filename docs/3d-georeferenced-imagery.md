# Georeferenced raster texture on measured terrain

The experimental 3D XYZ PNG and live 3D Tiles endpoints accept an optional
saved local physical GeoTIFF/COG layer selection:
```
/tiles3d/16/34120/23896.png?dem=auto&imagery=ign-orthophoto&imagery_opacity=100&imagery_blend=normal
/scene3d/16/34120/23896/tileset.json?dem=auto&imagery=ign-orthophoto&imagery_opacity=65&imagery_blend=multiply
```
Use `imagery=none` (default), `imagery=auto` (visible raster layers), or a
comma-separated list of up to four saved local raster layer IDs. No arbitrary
filesystem path, network URL, VRT or remote tile service is accepted. A
selected DEM is required. Saved raster display settings, layer order, opacity
and source-over blending are applied while warping the actual source to a
globally aligned EPSG:3857 texture lattice. Size is capped at 1024²; source
colour is sampled from original geographic XY on each measured DEM/draped
ground fragment, not from already rendered PNGs. Masked/NoData raster areas
retain base map paint, and missing DEM remains transparent. Raised objects
are rendered without terrain imagery; their positions/heights are unchanged.

Normal/multiply drape blend and 0–100% opacity are independent of saved
layer opacity. The CPU reference uses premultiplied-alpha bilinear sampling
to avoid dark borders at NoData. The GPU renderer binds the same imagery as a premultiplied linear-light filtered texture, including mipmaps and anisotropic sampling. CPU fallback uses geographic barycentric sampling. Strict hardware mode still requires a genuine graphics adapter.

Native live glTF embeds standard texture image buffer views and UVs from
the same physical geographic XY. It uses preblended opaque per-ground-paint
PNG textures, preserving masked cells and both blend modes without duplicating
or moving geometry. Exports are bounded to 24 different image paint
materials, 512² per image and 24 MiB embedded PNG data. The existing tileset
revision binds exact GLB bytes so source changes invalidate stale mesh URLs.

Raster cache identity includes saved layer ID, order, blend, opacity,
display settings, GeoTIFF device/inode/size/mtime/ctime revision and imagery
parameters. Unversioned sources (including external TIFF sidecars) bypass
final persistent and memory PNG caches; revisions are rechecked before
and after sampling. The existing DEM revision remains a separate input.

The response X-Map-Imagery records georeferenced raster drape, or raster
drape with simulated sensor effects when the separate synthetic optical
filter is enabled. Imported raster may be a real photo or georeferenced
cartographic map; it is not automatically classified as a satellite photo.
Keep source attribution in project metadata. Real demo uses a single
bounded public IGN BD ORTHO / Géoplateforme orthophoto extract under Licence
Ouverte ([official dataset](https://www.data.gouv.fr/datasets/bd-ortho-r));
Copernicus GLO30 measured DSM and © OpenStreetMap contributors ODbL vector
geometry. Actual photo resolution/date/coverage vary by provider; the WMS
extract is not a new independent satellite capture. No provider data is
checked into this repository.
