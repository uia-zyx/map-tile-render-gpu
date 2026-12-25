#!/bin/sh
set -eu
case "${1:-}" in
  --*-info|--help|--version) exec /usr/local/bin/map-entrypoint "$@" ;;
esac
g=$(cat /generations/active)
case "$g" in ''|*[!0-9a-f]*) echo "Invalid active region generation" >&2; exit 1 ;; esac
[ "${#g}" = 16 ] || exit 1
export MAP_CONFIG="/generations/$g/config.json"
export MAP_SHEET_SOURCE_PROVENANCE="/generations/$g/source.json"
MAP_SHEET_PROVENANCE_SHA256=$(cat "/generations/$g/source.sha256")
export MAP_SHEET_PROVENANCE_SHA256
export MAP_DEM_CONFIG="/generations/$g/dem-registry.json"
exec /usr/local/bin/map-entrypoint "$@"
