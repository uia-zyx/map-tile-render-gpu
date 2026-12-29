#!/bin/sh
# Explicit operator maintenance only, never on import or startup.
set -eu
mode=${1:-report}
case "$mode" in
  report) analyze=false;;
  analyze) analyze=true;;
  *) echo "Usage: postgis-maintenance.sh [report|analyze]" >&2; exit 2;;
esac
[ "$#" -le 1 ] || exit 2
target=${REGION_PG_ANALYZE_STATISTICS_TARGET:-250}
case "$target" in ''|*[!0-9]*) echo "Invalid statistics target" >&2; exit 2;; esac
[ "${#target}" -le 4 ] && [ "$target" -ge 100 ] && [ "$target" -le 1000 ] || { echo "Statistics target must be 100..1000" >&2; exit 2; }
# This runs inside the existing database container using its local socket.
# No source PBF, importer image, external database, or credential output.
exec psql -X -v ON_ERROR_STOP=1 -v "analyze=$analyze" -v "stats_target=$target" \
  -U "${POSTGRES_USER:-postgres}" -d "${POSTGRES_DB:-regional}" -f /app/postgis-maintenance.sql
