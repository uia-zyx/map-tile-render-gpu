#!/usr/bin/env bash
# Test-only deterministic WebGL2 on CPU CI runners. Never applied to Studio
# clients or the production Rust renderer; physical GPU remains unclaimed.
set -euo pipefail
for chrome in google-chrome google-chrome-stable chromium chromium-browser; do
  if command -v "$chrome" >/dev/null 2>&1; then
    exec "$chrome" --use-gl=angle --use-angle=swiftshader --enable-unsafe-swiftshader "$@"
  fi
done
echo "Chromium is required for MapLibre browser smoke" >&2
exit 127
