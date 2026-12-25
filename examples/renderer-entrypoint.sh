#!/bin/sh
set -eu
case "${1:-}" in
  --*-info|--help|--version) exec /usr/local/bin/map-entrypoint "$@" ;;
esac
[ ! -L /generations/active ] || exit 1
g=$(cat /generations/active)
case "$g" in ''|*[!0-9a-f]*) echo "Invalid active region generation" >&2; exit 1 ;; esac
[ "${#g}" = 16 ] || exit 1
[ ! -L "/generations/$g" ] || exit 1
[ ! -L "/generations/$g/style" ] || exit 1
[ ! -L "/generations/$g/vector" ] || exit 1
[ ! -L "/generations/$g/raster" ] || exit 1
[ -z "$(find "/generations/$g" -type l -print -quit)" ] || exit 1
if [ -d "/generations/$g/style" ]; then
  MAP_CONFIG="/generations/$g/style/config.json"
else
  # Explicitly migrated older named volume, without rewriting user files.
  MAP_CONFIG="/generations/$g/config.json"
fi
[ -f "$MAP_CONFIG" ] && [ ! -L "$MAP_CONFIG" ] || exit 1
export MAP_CONFIG
export MAP_SHEET_SOURCE_PROVENANCE="/generations/$g/source.json"
MAP_SHEET_PROVENANCE_SHA256=$(cat "/generations/$g/source.sha256")
export MAP_SHEET_PROVENANCE_SHA256
export MAP_DEM_CONFIG="/generations/$g/dem-registry.json"
exec /usr/local/bin/map-entrypoint "$@"
