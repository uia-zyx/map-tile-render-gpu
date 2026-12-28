# Preparing a local raster as COG

The built-in GDAL COG driver writes tiled GeoTIFF and internal overviews.
RustMap creates a **new** file without reprojection, rescaling, deleting or
modifying the source. It uses lossless DEFLATE (default) or explicit ZSTD.
JPEG is an explicit opt-in for unmasked, unpaletted Byte grayscale/RGB imagery
with no nodata or alpha. JPEG is lossy; do not use it for DEM or thematic data.

Profiles:
- imagery: average overview pyramid;
- DEM: single numeric elevation band, average overview pyramid, original
  data type, nodata and mask retained;
- categorical: integer classes, nearest by default or explicit mode, no
  interpolated class values.

GDAL's COG pyramid builds each 2× overview from the previous level. In
particular, average near nodata boundaries can differ from averaging all
base-grid values directly; the full-resolution lossless pixels remain exact.
Use original resolution for elevation analysis requiring exact samples.
CRS, geotransform, dimensions, band types, nodata, palette/scale/offset/unit
and mask flags are verified before publication. External TIFF sidecars,
network URLs, VRT and non-georeferenced rasters are rejected, not silently
ignored. Input and output SHA256, size, requested settings and overview sizes
are recorded in a separate JSON manifest. No source-cache revision is
weakened and no style changes are made.

## Local CLI / Rust SDK

Install GDAL command-line utilities including its COG driver. With the Rust
repository:
```sh
cargo build --locked --bin rustmap-cog
target/debug/rustmap-cog original.tif image-optimized.tif --kind imagery
target/debug/rustmap-cog elevation.tif elevation-optimized.tif --kind dem --compression zstd
target/debug/rustmap-cog classes.tif classes-optimized.tif --kind categorical --mode --block-size 256
```
An existing output/manifest is never overwritten. The CLI writes
`<output-stem>-cog-manifest.json`. Local default resource bounds: at most
1 billion cells, 16 input bands, 16 GiB input, 8 GiB output, 32 GiB decoded
pixels, two GDAL threads, 128 MiB cache, 30 min conversion timeout. The
public Rust asynchronous function `map_tile_render_gpu::data::cog::prepare_local`
accepts trusted local paths, options, configurable `CogLimits` and stage
callback. It uses same-filesystem no-clobber publication; Unix additionally
checks available disk and enforces a process file-size limit. Windows does
not provide that Unix pre-write file-size restriction. Do not expose local
paths or custom limits as untrusted network parameters.

## Studio / HTTP / Python SDK

In Data → Sources, expand a **saved** GeoTIFF asset and select **Prepare
optimized COG**. Choose profile/compression/block size, then create. The
actual job stages are inspect, convert, verify and publish, with cancellation
before publication. The optimized file appears in the project library; you
can explicitly connect it as a new source. Original layers are untouched.
A raw DEM output remains in the content-addressed DEM namespace.

Server reuses existing project upload budgets (32 MiB input/output, 16.8M
cells, 256 MiB project quota, 64 objects, two shared admissions; raw DEM initial admission has its existing 1M cell maximum), 64 MiB
GDAL cache and bounded 180s conversion. Large local imagery should be
prepared via the CLI; the UI is **not** an unbounded upload interface.

```text
POST   /api/projects/{project}/assets/cog
GET    /api/projects/{project}/assets/cog/{id}
DELETE /api/projects/{project}/assets/cog/{id}
```
POST JSON: `{"source_id":"saved-source","options":{"kind":"imagery","compression":"deflate","block_size":512}}`.
The server only resolves a saved project Asset source, never arbitrary client
paths. Result returns library asset and audit manifest; a separate persistent
server-owned project manifest is written away from TIFF siblings. Job state
is ephemeral across restart. The Python SDK methods are `start_cog`,
`cog_status`, `cancel_cog`. Cancellation kills the GDAL child while running;
once the serialized atomic publish begins it returns the publishing state
rather than promising a rollback of an already-created asset.

Official GDAL documentation: [COG driver](https://gdal.org/en/stable/drivers/raster/cog.html),
[gdal_translate](https://gdal.org/en/stable/programs/gdal_translate.html),
[gdaladdo](https://gdal.org/en/stable/programs/gdaladdo.html).
