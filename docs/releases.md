# Versioned Docker releases / Версионные Docker-релизы

The canonical GitHub repository is `uia-zyx/rust-map-studio`. Published
GitHub Releases with a tag such as `v1.2.3` or `v1.2.3-rc.1` trigger the
[release workflow](../.github/workflows/release-images.yml). No branch push,
draft, pull request or arbitrary workflow dispatch can publish a package.

## Run a published version

From the checkout of the same version (Windows PowerShell or Linux):

```powershell
python tools/start_renderer.py --release v1.2.3 --mode cpu
python tools/start_renderer.py --release v1.2.3 --example --mode cuda
```

The version above is an example, not a claim that this release exists.
`--release` downloads the published image, verifies its OCI version,
source, revision and architecture, and runs Compose with `--no-build`.
CPU, WGPU and CUDA modes remain distinct; auto mode can fall back to CPU
after the usual actual hardware probe. It does not import data or delete
volumes. Roll back by selecting the previous compatible published version
and its matching checkout/configuration.

First-time regional import is an explicit separate command, with the PBF
and settings configured in `examples/.env`:

```powershell
python tools/start_renderer.py --example --import-only --release v1.2.3
python tools/start_renderer.py --example --release v1.2.3 --mode cpu
```

The workflow creates `linux/amd64` images in the GHCR package
`ghcr.io/uia-zyx/rust-map-studio`:

- `cpu-v1.2.3` and `wgpu-v1.2.3`: separate Compose tags for the same
  standard runtime digest (both CPU and WGPU are supported).
- `cuda-v1.2.3`: CUDA target including compiled PTX and sm_89 CUBIN.
- `importer-v1.2.3`: regional Osmium Tool/PostGIS importer.

New GHCR packages are private by default. The workflow never changes
visibility or sharing; if access is restricted, authenticate with
`docker login ghcr.io` using an authorized account/token with
`read:packages`. Keep tokens out of files and command-line arguments.
A package owner may explicitly change package visibility separately
if public downloads are desired. No mutable `latest` tag is created.

For direct Compose use, set `MAP_CPU_IMAGE`, `MAP_WGPU_IMAGE`,
`MAP_CUDA_IMAGE` (or `MAP_IMPORTER_IMAGE` for the separate import file)
to the corresponding full versioned image name, then
`docker compose pull renderer-cpu` and
`docker compose up -d --no-build renderer-cpu`.
Use the correct service for the selected GPU. Local build defaults and
existing `.env.local` overrides are unchanged unless `--release` is used.

## Release gate and recovery

1. Review the exact main commit. Create/publish a versioned GitHub Release
   only for that commit. Never move a published tag.
2. The release gate confirms tag/commit/main ancestry and checks seven
   required workflow results for the exact SHA: Rust/render smoke
   (including regional import), CUDA kernel/CPU oracle, catalog,
   direct three-table, full regional cartography, DB resource profile, and the native/Python SDK consumer.
   Existing successful trusted push/dispatch runs are reused. Pending
   runs are waited for; missing/failed checks are executed at that
   commit through the same reusable workflows. Any failed gate blocks
   publishing.
3. Build from explicit tracked context allowlists, not the current
   operator filesystem. Only reviewed synthetic demo files/presets
   are included. No raw regional PBF, raster, DB, project, cache,
   local `.env` or token is included. CPU/WGPU share one build; CUDA
   and importer are separate. Upload by digest, verify actual built
   images, then promote version tags only after all image smokes pass.
   CUDA kernel packaging is tested without claiming a physical GPU on
   hosted runners.
4. Registry tags are verified back against the built digests. GHCR
   has no atomic multi-tag transaction; the workflow serializes release
   publishing, preflights every tag twice, refuses any pre-existing
   version tag and records all expected digests before promotion.
   If a registry failure leaves some tags published, do not overwrite
   them or move the Git tag. Review the job's digest summary and either
   complete only missing exact-digest tags after explicit owner review,
   or publish a new version. Do not modify package visibility automatically.

The release job grants `packages: write` only to the publication job;
validation uses read-only permissions. External actions are pinned to
reviewed commit SHAs. SDK validation generates internal artifacts only; neither crates.io nor PyPI publishing is enabled. See GitHub's [publishing Docker images guide](https://docs.github.com/en/actions/tutorials/publish-packages/publish-docker-images)
and Docker's [image/registry exporters](https://docs.docker.com/build/exporters/image-registry/).

## Кратко по-русски

1. Опубликуйте GitHub Release с тегом версии, например `v1.2.3`.
2. GitHub проверит точный commit, соберёт и проверит образы, затем
   опубликует версионные теги CPU/WGPU/CUDA и импортёра в GHCR.
3. Запуск без сборки: `python tools/start_renderer.py --release v1.2.3 --mode cpu`
   (для готового региона добавьте `--example`; для NVIDIA — `--mode cuda`).
   Импорт отдельно: `python tools/start_renderer.py --example --import-only --release v1.2.3`.
4. Существующие базы, проекты и volumes не удаляются. Приватный пакет
   требует `docker login ghcr.io`; workflow сам не меняет видимость.
   До завершения всех проверок версия не публикуется. Повторно
   существующий тег не перезаписывается.
