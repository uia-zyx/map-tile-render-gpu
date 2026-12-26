# Optional Panorama SDK civilian sheet export

This is a **local Linux operator tool**, separate from the RustMap Studio HTTP renderer and
its existing hybrid PDF export. It does not expose a server endpoint, execute arbitrary
commands, download SDK binaries, or convert an arbitrary RustMap project automatically.
No licensed SDK or proprietary classifier/template is shipped. Actual SDK rendering has
not been verified in this repository's CI; the contract tests use fake Python modules.

## Setup

Install and license the vendor's Linux GIS Constructor/compatible MAPAPI runtime
according to the [official product instructions](https://gisinfo.net/products/lin_gk_qt.htm).
Use the vendor's matching Python wrapper directory and correct native access library;
configure its dependent Qt/native libraries as the vendor directs. A license or dongle
may be required. No dongle emulation, license bypass or unlicensed distribution is supported.
Headless operation and Linux/Ubuntu availability depend on the installed version.
The bridge requests suppressed SDK dialogs and uses a separate bounded worker, but a
licensed environment is needed to verify that particular runtime in headless mode.

Prepare one authorized civilian native SITX map with real data, a compatible licensed
RSC/RSCZ classifier and licensed FRM marginal-decoration template. The native map's
passport must have the intended base scale and a valid frame. A civilian mapping and
classification of the source data must be performed and reviewed separately in licensed
GIS software; this tool does not invent classification codes, sheet metadata or survey dates.
Use only trusted local files and assets, never downloads from unknown sources. The SDK
is native software; run under a dedicated unprivileged user with read-only input mount
and no network if isolation is required. The worker timeout is not a security sandbox.

From the repo on Linux/WSL with a supported licensed Linux runtime:

```bash
mkdir -p examples/store/panorama/{inputs,outputs}
# Place your own licensed map.sitx, civil.rsc and civil.frm under inputs.
export PANORAMA_SDK_PYTHON_DIR=/absolute/path/to/vendor/python
export PANORAMA_GIS_ACCESS_LIBRARY=/absolute/path/to/vendor/access-library.so
python3 tools/panorama_sheet.py --check
python3 tools/panorama_sheet.py --civilian --map map.sitx --classifier civil.rsc \
  --frame civil.frm --scale 50000 --dpi 300 --job sheet-001
```

The check only verifies configured paths, not the license. A successful export creates
`examples/store/panorama/outputs/sheet-001/sheet.png` and `manifest.json`.
A job name is never overwritten. The manifest contains hashes of the three named inputs
and the output, projected inner/outer bounds, actual scale, dimensions and requested DPI.
Store permissions and backups are the operator's responsibility. The project already
ignores files under this store; do not force-add licensed assets or personal data.

## Native calls and output limitations

The official [Python MAPAPI interface](https://help.gisinfo.ru/api/python/mapapi.html)
and [site interface](https://help.gisinfo.ru/_modules/sitapi.html) document the following
functions used by the bridge:

- Open one native dataset with read-only access. Verify printing/passport permissions,
  one sheet, and matching scale; obtain the source frame from the native passport/frame.
- Append an in-memory temporary site using the chosen classifier, and apply the FRM with
  `mapAddMarginalRepresentationSiteUn`. The bridge does not add custom title text or guess
  classifier keys. The temporary site is disposed with the native document.
- Render the decorated projected extent using `mapPaintByFrameToFilePro`, computing
  pixel sizes from projected meters / scale × DPI / 0.0254. Output is native raster PNG
  and includes physical pixel-density metadata; printing at actual size preserves the
  projected map scale to pixel rounding. Ground distance distortion depends on projection.
  Maximum 10,000 by 10,000 pixels, 72–600 DPI, 256 MiB PNG.
- Input hashes are checked before/after use. Source data is not intentionally changed.
  Temporary export data is removed on ordinary failure; keep an OS read-only source
  mount when using any native SDK. The worker is terminated on timeout.
- Native vector PDF is **not** implemented or verified. Use the existing RustMap hybrid
  PDF path for ordinary Studio projects. No silent fallback marks Rust output as Panorama.

Compare against a licensed GIS export of the same civilian source map and FRM, at the same
scale and physical print dimensions. Verify frame ticks, coordinate labels, classifier
symbols, text, contour hierarchy, and absence of clipped marginal elements by visual
inspection, and compare the manifest's extent and scale with the source passport.
The template determines marginal text. This bridge does not certify a specific historic
standard, and no genuine Panorama image is claimed until this licensed visual check runs.

Run isolated contract tests:

```bash
python3 -m unittest discover -s tests -p test_panorama_sheet.py -v
```

Tests do not substitute fake pixels for a native SDK deliverable.
