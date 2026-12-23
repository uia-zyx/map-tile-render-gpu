#!/bin/sh
set -eu
: "${MAP_READER_PASSWORD:?example reader password is required}"
guard=$(cat /app/empty-query.sql)
# The default PG image creates its standard PostGIS extension tables; these do
# not count as user data. Any user relation or existing osm_demo schema blocks import.
empty=$(psql -XAt -v ON_ERROR_STOP=1 -c "$guard")
case "$empty" in t|f) ;; *) echo "Invalid database emptiness result" >&2; exit 1 ;; esac
if [ "$empty" != t ]; then
  echo 'SKIP: database already contains user data; no import, overwrite, or role change'
  exit 0
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 /app/prepare_osm.py /app/data/monaco-261222.osm.pbf "$work"
cd "$work"
# Recheck under transaction-scoped advisory lock to avoid concurrent imports.
# No DROP, TRUNCATE, -overwrite or upsert. Any failure rolls back the full import.
{
  printf 'BEGIN;\nSELECT pg_advisory_xact_lock(794512036);\n'
  cat /app/empty-query.sql
  printf '\\gset\n\\if :empty_database\n'
  cat /app/import.sql
  printf '\n\\else\n\\echo SKIP: existing database; no changes\n\\endif\nCOMMIT;\n'
} | psql -X -v ON_ERROR_STOP=1 -v reader_password="$MAP_READER_PASSWORD"
