#!/usr/bin/env bash
# Fresh disposable local PostgreSQL cluster only. No production connection.
set -euo pipefail
SCRIPT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
: "${PBF_FILE:?Set PBF_FILE to the pinned Monaco extract}"
: "${IMPOSM_MAPPING:?Set IMPOSM_MAPPING to official Imposm 0.15.0 mapping.json}"
: "${PGBIN:?Set PGBIN to the PostgreSQL 17 bin directory}"
OSM2PGSQL="${OSM2PGSQL:-osm2pgsql}"
IMPOSM="${IMPOSM:-imposm}"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/rustmap-osm-bench.XXXXXXXX")"
mkdir -p "$WORK/proof"
echo "Benchmark data and logs: $WORK"
PBF="$(realpath "$PBF_FILE")"
MAP="$(realpath "$IMPOSM_MAPPING")"
echo "9f15a769c9d95ca453044715339aa6b60498ac6715c2df13e8f0036840b47249 $PBF" | sha256sum -c
echo "92167ec3d175a5b7fbe73425d9de08e9b703694694feaba95647992d0f2faa87  $SCRIPT/candidate/flex-current.lua" | sha256sum -c
"$OSM2PGSQL" --version 2>&1 | grep -q '2\.1\.1'
"$IMPOSM" version | grep -qx '0.15.0'
python3 "$SCRIPT/candidate/generate-imposm-mapping.py" "$MAP" "$WORK/imposm-mapping.json"
# Explicitly ignore inherited PG service credentials/context and connection flags.
unset PGSERVICE PGSERVICEFILE PGOPTIONS PGPASSWORD PGPASSFILE PGSSLMODE PGSSLROOTCERT PGSSLCERT PGSSLKEY PGDATABASE PGUSER PGHOST PGHOSTADDR PGPORT
export PGHOST=127.0.0.1 PGPORT="${BENCH_PORT:-55347}" PGUSER="$(id -un)" PGDATABASE=osmbench
# initdb requires a non-root user. Trust confined to the ephemeral loopback cluster.
"$PGBIN/initdb" --auth=trust --locale=C --encoding=UTF8 -D "$WORK/pgdata" > "$WORK/proof/init.log"
"$PGBIN/pg_ctl" -D "$WORK/pgdata" -l "$WORK/proof/postgres.log" -o "-h 127.0.0.1 -k '' -p $PGPORT -c shared_buffers=64MB -c max_parallel_workers=2 -c max_parallel_workers_per_gather=0" start
trap '"$PGBIN/pg_ctl" -D "$WORK/pgdata" -m fast stop' EXIT
"$PGBIN/createdb" osmbench
psql(){ "$PGBIN/psql" -X -v ON_ERROR_STOP=1 "$@"; }
timed(){ local name="$1"; shift; python3 "$SCRIPT/candidate/timed.py" "$WORK/proof/$name.time" "$@" >"$WORK/proof/$name.log" 2>&1; }
flex(){ local schema="$1" mid="$2" style="$3" name="$4"; psql -c "CREATE SCHEMA $schema; CREATE SCHEMA $mid;"; timed "$name" "$OSM2PGSQL" --create --slim --drop --middle-schema="$mid" --output=flex --style="$SCRIPT/candidate/$style" --cache=256 --number-processes=2 "$PBF"; }
psql -c 'CREATE EXTENSION postgis; CREATE EXTENSION hstore;'
flex map_region middle flex-current.lua flex
psql -c 'ANALYZE map_region.planet_osm_point; ANALYZE map_region.planet_osm_line; ANALYZE map_region.planet_osm_polygon;'
timed layout "$PGBIN/psql" -X -f "$SCRIPT/candidate/partition-layout.sql"
GOMAXPROCS=2 timed imposm "$IMPOSM" import -connection "postgis://$PGUSER@$PGHOST:$PGPORT/$PGDATABASE?sslmode=disable" -mapping "$WORK/imposm-mapping.json" -read "$PBF" -write -optimize -cachedir "$WORK/imposmcache" -srid 3857 -dbschema-import imposm
python3 "$SCRIPT/candidate/bench.py" | tee "$WORK/proof/results.json"
flex direct_layout direct_middle flex-direct-layout.lua direct-flex
timed direct-attach "$PGBIN/psql" -X -f "$SCRIPT/candidate/attach-direct-layout.sql"
python3 "$SCRIPT/candidate/bench-direct.py" | tee "$WORK/proof/direct-results.json"
flex alltags alltags_middle flex-all-tags.lua alltags-flex
python3 "$SCRIPT/candidate/verify-alltags.py" | tee "$WORK/proof/alltags-results.json"
