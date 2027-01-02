#!/bin/sh
set -eu
case "${1:-}" in
  --*-info|--help|--version) exec /usr/local/bin/map-entrypoint "$@" ;;
esac
invalid() {
    echo "No validated active regional generation: $1. Inspect the one-shot importer logs (docker compose logs importer); preserve the current database and store." >&2
    exit 1
}
[ -f /generations/active ] && [ ! -L /generations/active ] || invalid "active pointer missing or invalid"
g=$(cat /generations/active)
case "$g" in ''|*[!0-9a-f]*) invalid "invalid active pointer" ;; esac
[ "${#g}" = 16 ] || invalid "invalid active pointer length"
[ -d "/generations/$g" ] && [ ! -L "/generations/$g" ] || invalid "generation directory missing or invalid"
[ ! -L "/generations/$g/style" ] || invalid "style symlink"
[ ! -L "/generations/$g/vector" ] || invalid "vector symlink"
[ ! -L "/generations/$g/raster" ] || invalid "raster symlink"
[ -z "$(find "/generations/$g" -type l -print -quit)" ] || invalid "generation contains symlinks"
if [ -d "/generations/$g/style" ]; then
  MAP_CONFIG="/generations/$g/style/config.json"
else
  # Explicitly migrated older named volume, without rewriting user files.
  MAP_CONFIG="/generations/$g/config.json"
fi
[ -f "$MAP_CONFIG" ] && [ ! -L "$MAP_CONFIG" ] || invalid "style config missing"
# Validate the importer-published commit metadata only; never open the PBF,
# contact source services, or change the database from the renderer.
if ! /usr/bin/python3 - "$g" "$MAP_CONFIG" <<'PY'
import json,re,sys
from pathlib import Path
g,config=sys.argv[1:]
root=Path("/generations")/g
try:
    manifest=json.loads((root/"manifest.json").read_text())
    source=json.loads((root/"source.json").read_text())
    digest=(root/"source.sha256").read_text().strip()
    registry=json.loads((root/"dem-registry.json").read_text())
    style=json.loads(Path(config).read_text())
    if not (re.fullmatch(r"[a-f0-9]{64}",digest)
            and manifest["generation"]==g
            and manifest["snapshot"]["sha256"]==digest
            and source["sha256"]==digest
            and isinstance(registry,list)
            and isinstance(style.get("layers"),list) and style["layers"]):
        raise ValueError("generation metadata mismatch")
except (OSError,ValueError,TypeError,KeyError,AttributeError):
    sys.exit(1)
PY
then invalid "committed manifest or provenance is missing or inconsistent"
fi
# An explicitly selected new region has its own seeded project store.
# Keep the prior project's root, revisions and data unmodified.
project_scope=$(/usr/bin/python3 -c 'import json,sys; p=json.load(open(sys.argv[1])); print(p.get("example_project_scope",""))' "/generations/$g/manifest.json")
unset MAP_TEGOLA_REGIONAL_EXPORT_SCOPE
if [ -n "$project_scope" ]; then
  if [ "$project_scope" != "$g" ]; then
    /usr/bin/python3 -c 'import json,re,sys; p=json.load(open(sys.argv[1])); assert re.fullmatch(r"[a-f0-9]{16}",sys.argv[2]) and p.get("dem_recovery_from", "")==sys.argv[2] and p.get("terrain",{}).get("mode")=="auto"' "/generations/$g/manifest.json" "$project_scope" || invalid "invalid regional project scope"
  fi
  project_parent="${MAP_PROJECTS_DIR:-/app/projects}/.regions"
  project_root="$project_parent/$project_scope"
  [ ! -L "$project_parent" ] && [ ! -L "$project_root" ] || invalid "regional project store symlink"
  mkdir -p "$project_root"
  export MAP_PROJECTS_DIR="$project_root"
  # Match mutable Tegola bindings to this project namespace. Immutable
  # MVT keys contain the attested data_revision and remain reusable.
  export MAP_TEGOLA_REGIONAL_EXPORT_SCOPE="$project_scope"
fi
export MAP_CONFIG
# Validated full snapshots are immutable under the read-only region_reader;
# the active pointer is rechecked before final PNG cache lookup/admission.
source_storage=$(/usr/bin/python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("storage","postgis"))' "/generations/$g/manifest.json")
case "$source_storage" in
  postgis)
    export MAP_POSTGIS_FINAL_STATIC_GENERATION="$g"
    export MAP_POSTGIS_FINAL_STATIC_POINTER=/generations/active
    ;;
  geoparquet|clickhouse)
    # Alternative generation is not a PostGIS/Tegola generation.
    unset MAP_POSTGIS_FINAL_STATIC_GENERATION MAP_POSTGIS_FINAL_STATIC_POINTER
    export MAP_TEGOLA_EXAMPLE_BOOTSTRAP=0 MAP_TEGOLA_ACTIVATION=0 MAP_EXAMPLE_SEED_PRESETS=0
    ;;
  *) invalid "unsupported source storage" ;;
esac
# Source generation is independent of paint revisions; rotate with validated import.
export MAP_SOURCE_REVISION="regional-$g${MAP_SOURCE_REVISION:+-$MAP_SOURCE_REVISION}"
export MAP_DISK_TILE_CACHE_EPOCH="regional-$g${MAP_DISK_TILE_CACHE_EPOCH:+-$MAP_DISK_TILE_CACHE_EPOCH}"
export MAP_RASTER_SOURCE_CACHE_EPOCH="regional-$g${MAP_RASTER_SOURCE_CACHE_EPOCH:+-$MAP_RASTER_SOURCE_CACHE_EPOCH}"
export MAP_SHEET_SOURCE_PROVENANCE="/generations/$g/source.json"
MAP_SHEET_PROVENANCE_SHA256=$(cat "/generations/$g/source.sha256")
export MAP_SHEET_PROVENANCE_SHA256
export MAP_DEM_CONFIG="/generations/$g/dem-registry.json"
exec /usr/local/bin/map-entrypoint "$@"
