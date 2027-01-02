# Example store

`asset-manifest.json` describes all shipped static styles, civilian SVG sources, elevation color palette, material maps, vegetation/models and their license/provenance. the ordinary Compose bootstrap (or optional `python tools/example_store.py`) copies the asset library from this checkout into `style/presets`, `style/presets-3d`, `style/assets/{materials,models}`, `symbols/originals` and the input background/palette. Copies already present are never replaced. The renderer itself embeds the standard assets and installs normalized trusted symbols at runtime; these plain copies are for inspection/customization, not replacement of built-ins. Templates use configured source aliases; the importer builds the actual regional style from real data.

The default PBF is `vector/north-caucasus-fed-district-261229.osm.pbf`; see `vector/default-source.json` for the official source, exact size and publisher MD5. Fresh `docker compose up -d --build` in `examples` downloads only this dated archive inside the one-shot importer when the exact default file is absent and the managed generation store is proven empty. Existing user PBFs or active generations are never overwritten or downloaded again. The 130 MB extract is not included in Git. For other regions set `MAP_PBF_DIRECTORY` and `MAP_PBF_FILE` in `.env.local`.

`raster/` is for supplied local raster inputs. Real regional DEM / relief / contours, generation configuration and the preserved PBF snapshot are created separately by the importer under `generations/<generation>/`; license acceptance and source coverage still apply. `cache/` and `projects/` remain runtime-only. No synthetic regional geometries, guessed DEM, credentials or mutable project data are committed. `python tools/example_store.py --check` checks the materialized assets without modifying files.


### Shared upload inbox

`data/` is the writable shared inbox, mounted at `/app/store/data` in every
renderer profile (including WSLg). The legacy `vector/` and `raster/` inputs
remain read-only to the renderer. Use Studio's shared store, or stream a file
without copying it into every project:

```sh
curl --fail-with-body --request POST --upload-file dem.tif -H "Content-Type: application/octet-stream" \
  'http://127.0.0.1:8082/api/store/files?name=dem.tif'
```

This path accepts georeferenced GeoTIFF/COG, raw OSM PBF and validated WGS84 GeoJSON (8 MiB direct-render safety limit). It streams file
chunks into a private `.upload-*` directory on the same filesystem, computes
SHA-256, checks physical metadata and publishes an immutable content-addressed
file under `data/` only after successful validation. Duplicate name and content
reuse the existing file; a different content hash generates a new name. An
interrupted/invalid request does not publish an incomplete dataset. A host
process can still run out of disk concurrently; failures are rejected, not
reported as successful uploads. Keep the service under the existing trusted
operator network boundary; it is not a public upload server.

There is no small fixed raw PBF/GeoTIFF file-size limit; capacity is controlled
by actual available bytes and `MAP_SHARED_STORE_RESERVE_MIB` (default 512 MiB,
allowed 64–1048576 MiB). Host `MAP_SHARED_DATA_HOST_DIR` may point to a different
pre-created directory with renderer UID/GID write access; existing operator data
are never deleted or chmod/chowned by the service. Proxy request-size and idle
timeouts must be configured for large uploads. Upload idle timeout is 60 s;
large streams can take much longer as long as data keep arriving. A PBF header
and block framing check is not full feature validation: its catalog entry is
**import required**, not a rendered layer or an automatically replaced database.
The GeoTIFF preflight checks actual CRS, numeric channel type and transform;
explicit terrain binding/processing still applies its own metre, NoData,
working-window and rendering constraints. Numeric imagery is not automatically
classified as a surveyed elevation model. Native GDAL validation is a restricted
adapter, not an OS sandbox. The existing regional one-shot importer remains
configured explicitly: an upload alone does not silently replace an active region
generation. To choose a new uploaded PBF for the **regional example**, set
`MAP_PBF_DIRECTORY=./store/data` and `MAP_PBF_FILE=<generated basename>.osm.pbf`
in `examples/.env.local` (use the actual `name` returned by the library; if
`MAP_SHARED_DATA_HOST_DIR` is customized, use that matching input directory).
Remove any conflicting old custom `OSM_PBF` override, then run the ordinary
`docker compose up -d --build` workflow when ready to switch regions. The
existing importer validates source identity and prepares a generation before
activation; the upload endpoint itself never starts that import.
