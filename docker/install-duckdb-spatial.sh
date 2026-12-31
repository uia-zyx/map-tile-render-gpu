#!/bin/sh
# Build-time only. DuckDB checks the signed extension's ABI and signature.
set -eu
dest=/opt/rustmap/duckdb
version=1.4.3
python3 -m venv "$dest"
"$dest/bin/python" -m pip install --no-deps --only-binary=:all: --no-cache-dir "duckdb==$version"
platform=$("$dest/bin/python" -I -c 'import duckdb; db=duckdb.connect(); print(db.sql("PRAGMA platform").fetchone()[0])')
case "$platform" in
  linux_amd64|linux_arm64) ;;
  *) echo "Unsupported signed DuckDB Spatial platform: $platform" >&2; exit 1 ;;
esac
curl -fSL --retry 3 --connect-timeout 20 --max-time 300 "https://extensions.duckdb.org/v$version/$platform/spatial.duckdb_extension.gz" -o "$dest/spatial.duckdb_extension.gz"
gzip -dc "$dest/spatial.duckdb_extension.gz" >"$dest/spatial.duckdb_extension"
rm "$dest/spatial.duckdb_extension.gz"
# Exact verified official x86_64 v1.4.3 binary digest from local benchmark.
if [ "$platform" = linux_amd64 ]; then
  printf '%s  %s\n' bd3077ba46c524a0440c810ae4067cee29e82ce4d95f40c44cfee1a5087d4afe "$dest/spatial.duckdb_extension" | sha256sum -c -
fi
chmod 0444 "$dest/spatial.duckdb_extension"
# Real smoke load, not a path-existence test. Never allow unsigned extensions.
"$dest/bin/python" -I - "$dest/spatial.duckdb_extension" "$version" <<'PY'
import duckdb,sys
assert duckdb.__version__==sys.argv[2]
db=duckdb.connect(":memory:")
db.execute("SET autoinstall_known_extensions=false")
db.execute("SET autoload_known_extensions=false")
db.execute("LOAD '"+sys.argv[1]+"'")
assert db.execute("SELECT ST_Intersects(ST_Point(1,1),ST_MakeEnvelope(0,0,2,2))").fetchone()==(True,)
PY
