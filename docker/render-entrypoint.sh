#!/bin/sh
set -eu

# Render's injected PORT and hostname are the only external routing values.
# An absent hostname is valid for local Docker testing (localhost guard only).
port=${PORT:-10000}
case "$port" in ''|*[!0-9]*) echo "Invalid PORT" >&2; exit 1;; esac
if ! [ "$port" -ge 1024 ] || ! [ "$port" -le 65535 ]; then
  echo "PORT must be 1024..65535 for the non-root public viewer" >&2; exit 1
fi
host=${RENDER_EXTERNAL_HOSTNAME:-}
if [ -n "$host" ]; then
  case "$host" in *[!a-z0-9.-]*) echo "Invalid Render hostname" >&2; exit 1;; esac
  printf '%s\n' "$host" | grep -Eq '^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.onrender\.com$' || {
    echo "Expected the exact Render onrender.com hostname" >&2; exit 1;
  }
  export MAP_ALLOWED_HOSTS="$host"
  export MAP_ALLOWED_ORIGINS="https://$host"
  export MAP_TILEJSON_ORIGIN="https://$host"
else
  unset MAP_ALLOWED_HOSTS MAP_ALLOWED_ORIGINS MAP_TILEJSON_ORIGIN
fi

# This image is a disposable public viewer. Clear any operator-only settings
# even if someone accidentally supplied them to the hosting service.
unset MAP_PROJECTS_DIR MAP_PATTERNS_DIR MAP_DEM_CONFIG MAP_EXAMPLE_SEED_PRESETS
unset MAP_AI_API_KEY OPENAI_API_KEY OPENROUTER_API_KEY MAP_DB_DSN MAP_MONACO_DSN
export MAP_BIND="0.0.0.0:$port"
export MAP_CONFIG=/app/demo/config.json MAP_WEB_DIST=/app/web/dist
# Prebuilt, root-owned immutable builtins only; POST upload is rejected.
export MAP_PATTERNS_DIR=/app/demo/patterns
export MAP_RENDERER=cpu MAP_REQUIRE_HARDWARE_GPU=0 MAP_PUBLIC_VIEWER=1
export MAP_AI_ENABLE=0 MAP_MVT_ENABLE=0
# Keep the 0.1 CPU / 512 MiB service bounded; native render permits and PNG
# cache also have a smaller budget in MAP_PUBLIC_VIEWER mode.
export TOKIO_WORKER_THREADS=1 GDAL_NUM_THREADS=1 GDAL_CACHEMAX=16
export OMP_NUM_THREADS=1 OPENBLAS_NUM_THREADS=1 MALLOC_ARENA_MAX=2
export HOME=/tmp TMPDIR=/tmp CPL_TMPDIR=/tmp
exec /usr/local/bin/map-tile-render-gpu
