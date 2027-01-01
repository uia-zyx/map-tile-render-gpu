#!/bin/sh
# Build-time only. Verify the pinned binary and DuckDB's own signed extension ABI.
set -eu
dest=/opt/rustmap/duckdb
version=1.4.3
cache=${MAP_DUCKDB_DOWNLOAD_CACHE:-/var/cache/rustmap-duckdb}
source_mode=${MAP_DUCKDB_EXTENSION_SOURCE:-auto}
case "$source_mode" in auto|official) ;; *) echo "MAP_DUCKDB_EXTENSION_SOURCE must be auto or official" >&2; exit 1 ;; esac
mkdir -p "$cache/pip"
python3 -m venv "$dest"
PIP_CACHE_DIR="$cache/pip" "$dest/bin/python" -m pip install --no-deps --only-binary=:all: "duckdb==$version"
platform=$("$dest/bin/python" -I -c 'import duckdb; db=duckdb.connect(); print(db.sql("PRAGMA platform").fetchone()[0])')
case "$platform" in
  linux_amd64|linux_arm64) ;;
  *) echo "Unsupported signed DuckDB Spatial platform: $platform" >&2; exit 1 ;;
esac
raw="$dest/spatial.duckdb_extension"
raw_tmp="$raw.tmp"
source_cache=
# Bound a stalled connection (e.g. 4 KiB/s) rather than waiting hours.
# Cache only complete downloads; all executable bytes are verified below.
fetch() {
  url=$1; target=$2; expected=$3
  if [ -f "$target" ]; then
    if [ -z "$expected" ] || printf '%s  %s\n' "$expected" "$target" | sha256sum -c -; then
      return 0
    fi
    rm -f "$target"
  fi
  part="$target.part.$$"
  if ! curl -fSL --retry 2 --retry-delay 1 --retry-max-time 180 \
      --connect-timeout 12 --speed-limit 32768 --speed-time 15 --max-time 180 "$url" -o "$part"; then
    rm -f "$part"; return 1
  fi
  if [ -n "$expected" ] && ! printf '%s  %s\n' "$expected" "$part" | sha256sum -c -; then
    rm -f "$part"; return 1
  fi
  mv -f "$part" "$target"
}
amd64_sha=bd3077ba46c524a0440c810ae4067cee29e82ce4d95f40c44cfee1a5087d4afe
# This is a byte-for-byte mirror of the pinned, signed official Linux x86_64
# extension. The wheel is a third-party distribution container: we DO NOT pip
# install it or execute any wheel code. Extract the exact known member only.
if [ "$platform" = linux_amd64 ] && [ "$source_mode" = auto ]; then
  wheel="$cache/duckdb_extension_spatial-$version-py3-none-manylinux2014_x86_64.whl"
  wheel_sha=3d85ac160ba3a12b38893bbd655497b29a679bf8a46c362792235b0e1119cc7b
  wheel_url=https://files.pythonhosted.org/packages/bf/64/63a5f825608d9d2d63bd1900a539f10823d307ed5635daed85c846ed0f88/duckdb_extension_spatial-1.4.3-py3-none-manylinux2014_x86_64.whl
  if fetch "$wheel_url" "$wheel" "$wheel_sha" &&
    python3 -I - "$wheel" "$raw_tmp" "$amd64_sha" <<'PY'
import hashlib,sys,zipfile
wheel,dest,expected=sys.argv[1:]
member="duckdb_extension_spatial/extensions/v1.4.3/spatial.duckdb_extension"
with zipfile.ZipFile(wheel) as archive:
    entries=[info for info in archive.infolist() if info.filename==member]
    assert len(entries)==1 and entries[0].file_size==87671358
    h=hashlib.sha256()
    with archive.open(entries[0]) as src, open(dest,"wb") as out:
        while chunk:=src.read(1024*1024):
            h.update(chunk)
            out.write(chunk)
    assert h.hexdigest()==expected,"Extension bytes differ from pinned official binary"
PY
  then
    mv -f "$raw_tmp" "$raw"
    source_cache="$wheel"
    echo "DuckDB Spatial: verified byte-identical PyPI mirror"
  else
    rm -f "$raw_tmp" "$wheel"
    echo "DuckDB Spatial: mirror unavailable, using official signed repository" >&2
  fi
fi
# The official repository is also the only path for Linux ARM64; don't substitute
# an unverified architecture binary. A cached archive is revalidated on each build.
if [ ! -f "$raw" ]; then
  archive="$cache/spatial-$version-$platform.duckdb_extension.gz"
  url="https://extensions.duckdb.org/v$version/$platform/spatial.duckdb_extension.gz"
  if ! fetch "$url" "$archive" ""; then
    echo "DuckDB Spatial download failed or stalled. Retry build, or use MAP_DUCKDB_SUPPORT=0 only if GeoParquet/DuckDB is not required." >&2
    exit 1
  fi
  if ! gzip -dc "$archive" >"$raw_tmp"; then rm -f "$archive" "$raw_tmp"; exit 1; fi
  mv -f "$raw_tmp" "$raw"
  source_cache="$archive"
fi
# Exact verified official x86_64 v1.4.3 raw digest regardless of download route.
if [ "$platform" = linux_amd64 ]; then
  if ! printf '%s  %s\n' "$amd64_sha" "$raw" | sha256sum -c -; then
    rm -f "$raw" "$source_cache"; exit 1
  fi
fi
chmod 0444 "$raw"
# Actual signature/ABI validation and spatial query. Never allow unsigned extensions.
if ! "$dest/bin/python" -I - "$raw" "$version" <<'PY'
import duckdb,sys
assert duckdb.__version__==sys.argv[2]
db=duckdb.connect(":memory:")
db.execute("SET autoinstall_known_extensions=false")
db.execute("SET autoload_known_extensions=false")
db.execute("LOAD '"+sys.argv[1]+"'")
assert db.execute("SELECT ST_Intersects(ST_Point(1,1),ST_MakeEnvelope(0,0,2,2))").fetchone()==(True,)
PY
then
  rm -f "$raw" "$source_cache"
  exit 1
fi
