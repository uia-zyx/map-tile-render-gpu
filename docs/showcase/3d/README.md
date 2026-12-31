# RustMap Studio showcase / Презентация

[1080p silent MP4](showcase.mp4) · [Animated preview](preview.gif) · [Poster](poster.webp) · [Architecture SVG](architecture.svg) · [Source/output hashes](source-provenance.json)

## What the presentation contains / Что показано

The presentation is a silent edited sequence of **actual renderer images and actual browser screenshots**. It is not a real-time screen recording, a performance benchmark, an original satellite observation, or a claim that every effect is supported by every backend. Transitions and slight presentation zooms only change the framing of actual images. Native PNG source resolution is shown on comparison cards; the 1920 × 1080 video is a presentation canvas, not the native pixel size of each tile.

Монтаж сделан без звука, из реальных PNG-рендеров и скриншотов браузера. Камера презентации и переходы изменяют лишь кадрирование готовых изображений. Это не запись реального времени, не спутниковая съёмка и не замер производительности GPU.

- **2D & Studio**: existing real Monaco OSM/PostGIS CPU capture (earlier UI); actual Liquid Glass interface verification explicitly uses a synthetic UI fixture; actual map sheet from the [verified atlas gallery](../topographic/README.md).
- **Native 3D**: V12/V15 source-derived PNGs for the Monaco test region, Copernicus GLO30 DSM, illustrative assets and PBR materials. Comparison of server HTTP captures from raster/software Vulkan and experimental CPU BVH paths. No physical hardware benchmark. CPU BVH does not claim full GI, hardware RT, or all PBR effects.
- **Solar and atmospheric rendering**: fixed-camera comparison of actual server PNGs. Clouds and optical response are synthetic. The V17 edition includes cumulus, stratus, cirrus and cumulonimbus as actual z11 2×2 software Vulkan HTTP mosaics; each constituent tile matches native proof hashes and backend/cloud-type headers. The V17 z19 roof-relief capture reports 182 source faces and 1,456 added triangles at 30 cm; its PNG is byte-identical to relief disabled at that resolution. No visible difference is claimed. For a replacement cloud proof, record the exact renderer, region/zoom, revision and verification type. Never label an isolated harness/replay as a full server proof.
- **Georeferenced imagery**: authorized IGN BD ORTHO aerial data is a real input, hybrid outputs are illustrations (including monochrome). Estimated buildings, synthetic traffic and weather are not surveyed or observed. Copernicus GLO30 is a DSM; grounding remains approximate.
- **Live 3D**: actual Chromium captures with source-derived GLB local geometry; browser effect parity differs from server PNG.
- **Examples**: five editable project styles and the render preset catalog are in [examples/scene3d](../../../examples/scene3d/README.md). Camera presets are separate from saved project styles and runtime capability-gated.

## Rebuild from verified captures

The public repository deliberately does not bundle raw PBF/DSM/orthophoto files, temporary server fixture stores, or every source frame. Generate a local example gallery using its documented workflow and provide the named capture files to the montage builder. `showcase-inputs.json` is a recipe for the exact initial proof set, not a downloader. Paths are relative to the selected source roots. The published `source-provenance.json` records logical basenames, original dimensions and SHA-256 hashes, actual evidence descriptions and final generated-media hashes; it contains no credentials or private absolute directory names.

Requirements for building the presentation: Python 3.10+, Pillow, FFmpeg (libx264 + palettegen/paletteuse) and DejaVu Sans fonts. No audio, network access, image-generation provider, or GPU is necessary. For non-Linux font locations supply `--font-dir`.

```sh
python tools/showcase_video.py \
  --workspace-root /path/to/actual-proof-captures \
  --temp-root /path/to/browser-captures \
  --output /path/to/showcase-output
```

To incorporate a later verified server cloud result **without altering or fabricating it**, replace the three cloud input slots. All replacements are hashed; the caption is mandatory when any cloud slot is replaced. Use the proof's actual renderer and version in its caption. If no full native server output exists, retain the previous verified capture and caption rather than claiming a newer rendering result.

```sh
python tools/showcase_video.py --workspace-root /path/to/proofs \
  --temp-root /path/to/browser-captures --output /path/to/showcase-output \
  --replace cloud-clear=/path/to/clear.png \
  --replace cloud-raster=/path/to/native-raster.png \
  --replace cloud-raytrace=/path/to/native-raytrace.png \
  --cloud-evidence 'Verified native HTTP PNG captures; revision/zoom'
```

For a verified later cloud-type gallery, use three or four explicitly labeled cloud panels instead of the earlier clear/raster/raytrace comparison. Optionally add one more slide with one to four verified server PNG captures (e.g. geometry relief or localized volumetric fog). Keep the evidence caption accurate. For a single panel, use `--extra-note` to state what changed in geometry and what did or did not change in the actual PNG:

```sh
python tools/showcase_video.py --workspace-root /path/to/proofs \
  --temp-root /path/to/browser-captures --output /path/to/showcase-output \
  --cloud-panel Cumulus=/path/to/cumulus.png \
  --cloud-panel Stratus=/path/to/stratus.png \
  --cloud-panel Cirrus=/path/to/cirrus.png \
  --cloud-panel Cumulonimbus=/path/to/cumulonimbus.png \
  --cloud-evidence 'Verified native HTTP PNG captures; revision/zoom' \
  --extra-panel 'Relief off'=/path/to/relief-off.png \
  --extra-panel 'Relief 30 cm'=/path/to/relief-on.png \
  --extra-title 'Surface geometry detail' \
  --extra-evidence 'Verified native PNG captures; same tile and camera'
```

Supply one or more `--proof-metrics /path/to/metrics.json` files to validate HTTP proof hashes and preserve backend, cloud type, zoom and render headers in the public provenance. Four-tile mosaics are verified pixel-for-pixel against all four hashed original PNGs. When proof metrics are supplied, every additional cloud/detail panel must have a matching verified entry or the builder fails.

Use `--cards-only` for layout review and replace other named slots with `--replace KEY=PATH`. Validate the output using `ffprobe`, and inspect decoded frames at the start, every transition and final card. Delivery budgets: 15 MiB H.264 MP4, 5 MiB looping GIF. Use `--repository-optimize` to also create a compact 1080p H.264 derivative (CRF 26, slow preset, same complete silent timeline) in `repository/`. The public README may link that version; its matching provenance records the derivative and full-quality master hashes. Copy only `showcase.mp4`, `preview.gif`, `poster.webp` and `source-provenance.json` from the chosen matching output folder into this folder once accepted; keep temporary `cards/` and raw data outside Git.

## Attribution / Источники и лицензии

- © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright), ODbL 1.0; regional snapshot acquired via Geofabrik. Earlier real 2D gallery: [source manifest](../monaco/source-manifest.json), [published captures](../monaco/published-media.json).
- Produced using Copernicus WorldDEM-30 © DLR e.V. 2010–2014 and © Airbus Defence and Space GmbH 2014–2018 provided under COPERNICUS by the European Union and ESA; all rights reserved. The organisations in charge of the Copernicus programme by law or by delegation do not incur any liability for any use of the Copernicus WorldDEM-30. [Copernicus DEM license](https://documentation.dataspace.copernicus.eu/APIs/SentinelHub/Data/DEM/resources/license/License-COPDEM-30.pdf).
- Imagery: [IGN BD ORTHO / Géoplateforme](https://www.data.gouv.fr/datasets/bd-ortho-r), Licence Ouverte. Aerial input is distinct from rendered atmospheric/sensor effects.
- [Poly Haven](https://polyhaven.com/) CC0 material and foliage derivatives. Other bundled original/third-party assets retain their own source licenses; see project assets and example docs.
- RustMap Studio and the implemented Liquid Glass interface: project license and third-party notices in the repository. The montage layout and architecture diagram were prepared for RustMap Studio.
