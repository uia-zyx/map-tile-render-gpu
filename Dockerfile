# Persistent pinned Tegola Go library helper; no HTTP server or per-tile process.
FROM golang:1.23.4-bookworm AS tegola-build
WORKDIR /app/tools/tegola-ipc
COPY tools/tegola-ipc/go.mod tools/tegola-ipc/go.sum ./
RUN go mod download && go mod verify
COPY tools/tegola-ipc/*.go ./
RUN CGO_ENABLED=0 GOTOOLCHAIN=local go build -mod=readonly -trimpath -o /rms-tegola-ipc .

FROM node:22-bookworm AS web-build
WORKDIR /app/web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

FROM rust:1.89-bookworm AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock LICENSE ./
COPY sdk/README.md sdk/README.md
COPY sdk/examples/render_vector.rs sdk/examples/render_vector.rs
COPY src src
COPY examples/presets examples/presets
COPY examples/tests/geometry_preparation_profile.rs examples/tests/geometry_preparation_profile.rs
COPY web web
ARG MAP_FEATURES="ai-provider"
ARG MAP_POSTGIS_PARENT_PACKED=auto
RUN set -eu; case "$MAP_POSTGIS_PARENT_PACKED" in \
      0) cargo build --release --locked --features "$MAP_FEATURES" ;; \
      1|auto) cargo build --release --locked --features "$MAP_FEATURES" --features packed-parent-cache ;; \
      *) echo "MAP_POSTGIS_PARENT_PACKED must be auto, 0 or 1" >&2; exit 1 ;; \
    esac
FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends libvulkan1 vulkan-tools mesa-vulkan-drivers libegl1 libgl1 libglvnd0 libgl1-mesa-dri mesa-utils fonts-dejavu-core fonts-dejavu-extra fonts-liberation2 fonts-noto-core libsqlite3-0 libwebp7 gdal-bin python3-gdal python3-pil python3-cairo python3-pip poppler-utils ca-certificates curl && rm -rf /var/lib/apt/lists/* && useradd --system --uid 10001 --create-home renderer
WORKDIR /app
# Hash-pinned pure Python NOAA WMM2025 legacy-C port; no runtime network calls.
RUN printf '%s\n' 'pygeomag==1.1.0 --hash=sha256:b08fc5de7ca545721e511f62a342d415a4d76e695fec28ef9ef255e994e6727b' > /tmp/map-wmm-requirements.txt && /usr/bin/python3 -m pip install --no-deps --only-binary=:all: --require-hashes --no-cache-dir --target /opt/map-python -r /tmp/map-wmm-requirements.txt && rm /tmp/map-wmm-requirements.txt
ENV PYTHONPATH=/opt/map-python
RUN install -d -o renderer -g renderer /app/projects
COPY --from=build /app/target/release/map-tile-render-gpu /usr/local/bin/map-tile-render-gpu
COPY --from=tegola-build /rms-tegola-ipc /usr/local/bin/rms-tegola-ipc
ENV MAP_TEGOLA_IPC_BINARY=/usr/local/bin/rms-tegola-ipc
COPY --from=web-build /app/web/dist /app/web/dist
COPY config.json config.civil.example.json config.catalog.example.json .
COPY data data
ENV MAP_BIND=0.0.0.0:8080 MAP_CONFIG=/app/config.json MAP_RENDERER=auto MAP_WEB_DIST=/app/web/dist
COPY docker/entrypoint.sh /usr/local/bin/map-entrypoint
RUN sed -i 's/\r$//' /usr/local/bin/map-entrypoint && chmod 0755 /usr/local/bin/map-entrypoint && sh -n /usr/local/bin/map-entrypoint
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
COPY --from=cuda-kernel /build/map-raster.ptx /build/map-raster-sm89.cubin /usr/local/share/map-tile-render-gpu/
ENV MAP_RENDERER=cuda MAP_GPU_VENDOR=nvidia MAP_REQUIRE_HARDWARE_GPU=1 NVIDIA_DRIVER_CAPABILITIES=compute,utility

# Default CPU/wgpu image; optional codec is enabled only for eligible sources.
FROM runtime AS default
