# syntax=docker/dockerfile:1.7
# Persistent pinned Tegola Go library helper; no HTTP server or per-tile process.
FROM golang:1.23.4-bookworm AS tegola-build
WORKDIR /app/tools/tegola-ipc
COPY tools/tegola-ipc/go.mod tools/tegola-ipc/go.sum ./
RUN go mod download && go mod verify
COPY tools/tegola-ipc/*.go ./
RUN --mount=type=cache,id=rustmap-go123-build,target=/root/.cache/go-build,sharing=locked \
    CGO_ENABLED=0 GOTOOLCHAIN=local go build -mod=readonly -trimpath -o /rms-tegola-ipc .

FROM node:22-bookworm AS web-build
WORKDIR /app/web
COPY web/package.json web/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm,sharing=locked npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build

FROM rust:1.89-bookworm AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock LICENSE ./
COPY sdk/README.md sdk/README.md
COPY sdk/examples/render_vector.rs sdk/examples/render_vector.rs
# Dependency acquisition is independent from source/Studio edits. Rust assets
# are embedded at compile time from the exact complete src tree below.
RUN cargo fetch --locked
COPY src src
COPY examples/presets examples/presets
COPY examples/scene3d/scene_presets.json examples/scene3d/scene_styles.json examples/scene3d/style.json examples/scene3d/
COPY examples/scene3d/blender/render_glb.py examples/scene3d/blender/render_glb.py
COPY examples/scene3d/blender/water_material.py examples/scene3d/blender/water_material.py
COPY examples/scene3d/blender/forest_proxies.py examples/scene3d/blender/forest_proxies.py
COPY examples/scene3d/blender/weather_volume.py examples/scene3d/blender/weather_volume.py
COPY examples/scene3d/blender/night_lighting.py examples/scene3d/blender/night_lighting.py
COPY examples/tests/geometry_preparation_profile.rs examples/tests/geometry_preparation_profile.rs
# Only these checked-in HTML files are embedded by Rust. Vite compiles the
# independent Studio source above; UI-only edits no longer rebuild native Rust.
COPY web/legacy.html web/docs.html web/docs.en.html web/
ARG MAP_FEATURES="ai-provider"
RUN --mount=type=cache,id=rustmap-target-rust189,target=/app/target,sharing=locked \
    cargo build --release --locked --bin map-tile-render-gpu --features "$MAP_FEATURES" \
    && install -D -m 0755 target/release/map-tile-render-gpu /out/map-tile-render-gpu
FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends libvulkan1 vulkan-tools mesa-vulkan-drivers libegl1 libgl1 libglvnd0 libgl1-mesa-dri mesa-utils fonts-dejavu-core fonts-dejavu-extra fonts-liberation2 fonts-noto-core libsqlite3-0 libwebp7 gdal-bin python3-gdal python3-pil python3-cairo python3-pip poppler-utils ca-certificates curl && rm -rf /var/lib/apt/lists/* && useradd --system --uid 10001 --create-home renderer
WORKDIR /app
# Hash-pinned pure Python NOAA WMM2025 legacy-C port; no runtime network calls.
RUN printf '%s\n' 'pygeomag==1.1.0 --hash=sha256:b08fc5de7ca545721e511f62a342d415a4d76e695fec28ef9ef255e994e6727b' > /tmp/map-wmm-requirements.txt && /usr/bin/python3 -m pip install --no-deps --only-binary=:all: --require-hashes --no-cache-dir --target /opt/map-python -r /tmp/map-wmm-requirements.txt && rm /tmp/map-wmm-requirements.txt
ENV PYTHONPATH=/opt/map-python
# Offline alternate GeoParquet source. Optional minimal image via MAP_DUCKDB_SUPPORT=0.
# Install once at build, with its own interpreter for isolated (-I) workers.
ARG MAP_DUCKDB_SUPPORT=1
ARG MAP_DUCKDB_EXTENSION_SOURCE=auto
COPY docker/install-duckdb-spatial.sh /tmp/install-duckdb-spatial.sh
RUN --mount=type=cache,id=rustmap-duckdb-download-v1,target=/var/cache/rustmap-duckdb,sharing=locked case "$MAP_DUCKDB_SUPPORT" in \
      1) apt-get update && apt-get install -y --no-install-recommends python3-venv \
         && sh /tmp/install-duckdb-spatial.sh && rm -rf /var/lib/apt/lists/* ;; \
      0) ;; \
      *) echo "MAP_DUCKDB_SUPPORT must be 0 or 1" >&2; exit 1 ;; \
    esac && rm /tmp/install-duckdb-spatial.sh
ENV MAP_DUCKDB_PYTHON=/opt/rustmap/duckdb/bin/python MAP_DUCKDB_SPATIAL_EXTENSION=/opt/rustmap/duckdb/spatial.duckdb_extension
# Explicit operator opt-in; regular renderer image is unchanged.
# Pin the official binary archive and verify SHA-256 before extraction.
ARG MAP_BLENDER_SUPPORT=0
RUN case "$MAP_BLENDER_SUPPORT" in \
  0) ;; \
  1) test "$(dpkg --print-architecture)" = amd64 \
     && apt-get update && apt-get install -y --no-install-recommends xz-utils libx11-6 libx11-xcb1 libxi6 libxrender1 libxfixes3 libxkbcommon0 libxkbcommon-x11-0 libsm6 libice6 libxxf86vm1 libxrandr2 libxcursor1 libxinerama1 libgomp1 libglib2.0-0 libfontconfig1 libdbus-1-3 libasound2 \
     && curl --fail --location --retry 3 --proto '=https' -o /tmp/blender.tar.xz 'https://download.blender.org/release/Blender4.3/blender-4.3.2-linux-x64.tar.xz' \
     && echo '4da1c956673c0485e63054e563ee69198cc8f80d8157dd7592dffc8a6a5592e6  /tmp/blender.tar.xz' | sha256sum -c - \
     && mkdir -p /opt/blender && tar -xJf /tmp/blender.tar.xz -C /opt/blender --strip-components=1 \
     && /opt/blender/blender --version && rm /tmp/blender.tar.xz && rm -rf /var/lib/apt/lists/* ;; \
  *) echo "MAP_BLENDER_SUPPORT must be 0 or 1" >&2; exit 1 ;; \
  esac
RUN install -d -o renderer -g renderer /app/projects
ENV MAP_TEGOLA_IPC_BINARY=/usr/local/bin/rms-tegola-ipc
ENV MAP_BIND=0.0.0.0:8080 MAP_CONFIG=/app/config.json MAP_RENDERER=auto MAP_WEB_DIST=/app/web/dist
COPY docker/entrypoint.sh /usr/local/bin/map-entrypoint
RUN sed -i 's/\r$//' /usr/local/bin/map-entrypoint && chmod 0755 /usr/local/bin/map-entrypoint && sh -n /usr/local/bin/map-entrypoint
# Standalone opt-in has no Compose host cache mount. Provision only the
# image-owned parent; the entrypoint creates/checks private Tegola children.
RUN install -d -o renderer -g renderer -m 0755 /app/store /app/store/cache /app/store/data
# Independently linked final layers: a Studio-only change does not recopy
# the Rust or Go binaries, and a Rust-only change does not recopy Studio.
# Keep all RUN instructions above these copies to reuse common runtime setup.
COPY --link LICENSE /usr/share/doc/rustmap-studio/LICENSE
COPY --link src/engine/material_assets/manifest.json /usr/share/doc/rustmap-studio/material-assets.json
COPY --link src/engine/scene_assets/provenance.json src/engine/scene_assets/leaf_cutout_provenance.json src/engine/scene_assets/nature-license.md /usr/share/doc/rustmap-studio/scene-assets/
COPY --link config.json config.civil.example.json config.catalog.example.json /app/
COPY --link data /app/data
COPY --link --from=build /out/map-tile-render-gpu /usr/local/bin/map-tile-render-gpu
COPY --link --from=tegola-build /rms-tegola-ipc /usr/local/bin/rms-tegola-ipc
COPY --link --from=web-build /app/web/dist /app/web/dist
USER renderer
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s --start-period=20s CMD curl -fsS http://127.0.0.1:8080/healthz || exit 1
ENTRYPOINT ["/usr/local/bin/map-entrypoint"]

# Opt-in CUDA image. The default stage below does not depend on NVCC.
FROM nvidia/cuda:12.5.1-devel-ubuntu22.04 AS cuda-kernel
WORKDIR /build
COPY src/engine/cuda_kernel.cu ./cuda_kernel.cu
RUN nvcc --version && nvcc --ptx --gpu-architecture=compute_75 --fmad=false --prec-div=true --prec-sqrt=true -O3 cuda_kernel.cu -o map-raster.ptx && nvcc --cubin --gpu-architecture=sm_89 --fmad=false --prec-div=true --prec-sqrt=true -O3 cuda_kernel.cu -o map-raster-sm89.cubin && test -s map-raster.ptx && test -s map-raster-sm89.cubin

FROM runtime AS cuda
COPY --link --from=cuda-kernel /build/map-raster.ptx /build/map-raster-sm89.cubin /usr/local/share/map-tile-render-gpu/
ENV MAP_RENDERER=cuda MAP_GPU_VENDOR=nvidia MAP_REQUIRE_HARDWARE_GPU=1 MAP_OBLIQUE_BACKEND=auto NVIDIA_DRIVER_CAPABILITIES=compute,graphics,utility

# Default CPU/wgpu image; optional codec is enabled only for eligible sources.
FROM runtime AS default
