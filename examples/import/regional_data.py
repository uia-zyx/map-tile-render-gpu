"""Bounded regional PBF snapshot and real elevation preparation.

Source files are read-only; only generation-owned staging paths are written.
No database operations, no remote map tiles, no invented elevations.
"""
from __future__ import annotations

import hashlib
import http.client
import json
import math
import os
from pathlib import Path
import re
import resource
import signal
import shutil
import stat
import subprocess
import tempfile
import time
from datetime import datetime
import urllib.error
import urllib.request

HERE = Path(__file__).parent
PBF_MAX_BYTES = 2 * 1024**3
GIB = 1024**3
MAX_PBF_GIB = 512
DEFAULT_JOB_SECS = 10800
MAX_JOB_SECS = 604800
DEM_TILE_MAX_BYTES = 128 * 1024**2
DEM_TOTAL_MAX_BYTES = 2 * 1024**3
# Existing native local-window renderer authorization; derived 2D DEM stays bounded separately.
DEM_NATIVE_MAX_BYTES = 8 * GIB
DEM_NATIVE_MAX_DIMENSION = 262_144
DEM_NATIVE_MAX_CELLS = 16_000_000_000
DEM_NATIVE_COARSE_CELLS = 1_000_000
DEM_MAX_CELLS = 16_777_216
# Space for bounded float mosaic, color raster, masks and derived products.
DEM_RENDER_RESERVE_BYTES = 512 * 1024**2
VECTOR_MAX_BYTES = 8 * 1024**2
# The legacy GeoJSON cap remains for old immutable generations and small
# height/background vectors, never for a new region-wide contour network.
CONTOUR_STORAGE = "postgis-fgb-v1"
LEGACY_CONTOUR_STORAGE = "geojson"
CONTOUR_FILE_MAX_BYTES = (1 << 63) - 1

COPERNICUS_ROOT = "https://copernicus-dem-30m.s3.amazonaws.com/"
COPERNICUS_GLO90_ROOT = "https://copernicus-dem-90m.s3.amazonaws.com/"
COPERNICUS_LICENSE = "https://dataspace.copernicus.eu/explore-data/data-collections/copernicus-contributing-missions/collections-description/COP-DEM"
DEM_LICENCE_NOT_ACCEPTED = "Copernicus licence not accepted; set DEM_ACCEPT_COPERNICUS_LICENSE=1 to enable real automatic relief"
COPERNICUS_NOTICE = (
    "produced using Copernicus WorldDEM-30 © DLR e.V. 2010-2014 and © Airbus Defence and Space GmbH "
    "2014-2018 provided under COPERNICUS by the European Union and ESA; all rights reserved. "
    "The organisations in charge of the Copernicus programme by law or by delegation do not incur any "
    "liability for any use of the Copernicus WorldDEM-30."
)
COPERNICUS_GLO90_NOTICE = COPERNICUS_NOTICE.replace("WorldDEM-30", "WorldDEM-90")
OSM_NOTICE = "© OpenStreetMap contributors (ODbL 1.0, https://www.openstreetmap.org/copyright)"
HEX = re.compile(r"[0-9a-f]{64}\Z")
GENERATION = re.compile(r"[a-f0-9]{16}\Z")


def remaining(deadline, ceiling=None):
    if deadline is None:return ceiling
    seconds=deadline-time.monotonic()
    if seconds<=0:raise TimeoutError("Regional import exhausted configured wall-clock budget")
    return min(seconds,ceiling) if ceiling is not None else seconds


def sha256(path: Path, deadline=None) -> str:
    with path.open("rb") as stream:
        if deadline is None:return hashlib.file_digest(stream,"sha256").hexdigest()
        digest=hashlib.sha256()
        while chunk:=stream.read(8*1024**2):
            remaining(deadline);digest.update(chunk)
        return digest.hexdigest()


def copy_snapshot(source,target,deadline=None,max_bytes=PBF_MAX_BYTES):
    # Bounded streaming copy; never overwrite a prior managed generation.
    copied=0
    with source.open("rb") as inp,target.open("xb") as out:
        while chunk:=inp.read(8*1024**2):
            remaining(deadline)
            copied+=len(chunk)
            if copied>max_bytes:raise ValueError("PBF staging copy exceeds configured byte limit")
            out.write(chunk)


def regular(path: Path, limit: int) -> int:
    try:info = path.stat(follow_symlinks=False)
    except FileNotFoundError as exc:
        raise FileNotFoundError(f"{path.name}: source file missing; use a complete regular file") from exc
    if stat.S_ISLNK(info.st_mode):
        raise ValueError(f"{path.name}: symbolic links not allowed")
    if stat.S_ISDIR(info.st_mode):
        hint="; Docker may have mounted a directory instead of the PBF; use examples/compose.yml with MAP_PBF_FILE" if path.name=="source.osm.pbf" else ""
        raise ValueError(f"{path.name}: directory, expected a regular file{hint}")
    if not stat.S_ISREG(info.st_mode):
        raise ValueError(f"{path.name}: not a regular file")
    if info.st_size==0:
        raise ValueError(f"{path.name}: empty file (0 bytes); provide the complete source")
    if info.st_size>limit:
        raise ValueError(f"{path.name}: {info.st_size} bytes exceeds configured limit {limit} bytes")
    return info.st_size


def write_json(path: Path, value) -> None:
    path.write_text(json.dumps(value, ensure_ascii=False, sort_keys=True, indent=2, allow_nan=False) + "\n", encoding="utf-8")


def bounded_int(value, name, lo, hi):
    val = int(value)
    if not lo <= val <= hi:
        raise ValueError(f"{name} must be in [{lo}, {hi}]")
    return val


def checked_bbox(value) -> list[float]:
    # osmium 1.18 JSON emits [west,south,east,north]; older output may
    # represent a box as [[west,south],[east,north]].
    if isinstance(value, list) and len(value) == 2 and all(isinstance(p, list) and len(p) == 2 for p in value):
        value = value[0] + value[1]
    if not isinstance(value, list) or len(value) != 4 or any(type(v) not in (int, float) or not math.isfinite(v) for v in value):
        raise ValueError("Invalid or missing geographic extent")
    west, south, east, north = map(float, value)
    if not (-180 <= west < east <= 180 and -90 <= south < north <= 90):
        raise ValueError("Expected a nonempty WGS84 bounding rectangle (west < east, south < north)")
    return [west, south, east, north]


def checked_dem_bbox(value) -> list[float]:
    """Only the selected terrain AOI needs a bounded local UTM projection.
    A raw vector/PBF extent never goes through this restriction."""
    west, south, east, north = checked_bbox(value)
    if not (-80 <= south < north <= 84):
        raise ValueError("DEM extent outside UTM latitude coverage (-80..84)")
    if east-west>12 or north-south>12:
        raise ValueError("DEM extent exceeds 12° span; set REGION_BBOX to a smaller local area")
    return [west,south,east,north]


def plan_terrain(bbox,settings,explicit=False):
    """No network or GDAL work until the selected terrain plan is bounded.
    Automatic (not manual/explicit-invalid) constraints leave usable vector
    data and an explicit recorded no-relief reason, never invented height."""
    mode=settings["dem_mode"]
    if mode=="off":return settings,None
    try:
        checked_dem_bbox(bbox)
        if mode=="auto":
            dem_tiles(bbox,settings.get("max_tiles",0))
    except ValueError as exc:
        if mode!="auto" or explicit:raise
        return {**settings,"dem_mode":"off"},str(exc)
    if mode=="auto" and not settings["copernicus_license"]:
        return {**settings,"dem_mode":"off"},DEM_LICENCE_NOT_ACCEPTED
    return settings,None



def retry_previous_tile_cap(terrain,bbox,settings):
    """Allow explicit staged recovery without silently invalidating a prior generation."""
    reason=terrain.get("reason","")
    if (terrain.get("mode")!="off" or settings["dem_mode"]!="auto"
            or not re.search(r"1° tiles; (?:explicit DEM_MAX_TILES )?cap ",reason)):
        return False
    effective,_=plan_terrain(bbox,settings)
    return effective["dem_mode"]=="auto"


def retry_previous_dem_licence(terrain,bbox,settings):
    """Only a recorded automatic licence skip and a new explicit operator
    acceptance can enable staged recovery. Never grant consent ourselves.
    """
    if (terrain.get("mode")!="off" or terrain.get("requested_mode")!="auto"
            or terrain.get("reason")!=DEM_LICENCE_NOT_ACCEPTED
            or settings.get("dem_mode")!="auto" or settings.get("copernicus_license") is not True):
        return False
    effective,_=plan_terrain(bbox,settings)
    return effective["dem_mode"]=="auto"


def union_bbox(a, b):
    return checked_bbox([min(a[0], b[0]), min(a[1], b[1]), max(a[2], b[2]), max(a[3], b[3])])


def _header_timestamp(info) -> str | None:
    raw = info.get("header", {}).get("option", {}).get("osmosis_replication_timestamp")
    if isinstance(raw, str) and re.fullmatch(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z", raw):
        datetime.fromisoformat(raw.replace("Z", "+00:00"))
        return raw
    return None


def inspect_pbf(source: Path, expected: str = "", max_bytes=PBF_MAX_BYTES, deadline=None, inspect_seconds=900) -> dict:
    if source.is_file() and source.stat().st_size>max_bytes:
        raise ValueError(f"PBF exceeds configured OSM_MAX_PBF_GIB byte limit ({max_bytes} bytes); no partial import")
    size = regular(source,max_bytes)
    actual = sha256(source,deadline)
    if expected and (not HEX.fullmatch(expected.lower()) or actual != expected.lower()):
        raise ValueError("PBF SHA256 mismatch; nothing imported")
    raw = subprocess.check_output(["osmium", "fileinfo", "-e", "-j", str(source)], timeout=remaining(deadline,inspect_seconds))
    if len(raw) > 1024 * 1024:
        raise ValueError("Unexpectedly large osmium metadata")
    info = json.loads(raw)
    if info.get("file", {}).get("format") != "PBF" or info.get("header", {}).get("with_history") is not False:
        raise ValueError("A full current OSM PBF snapshot is required, not XML/history/changes")
    data = info.get("data", {})
    counts = data.get("count", {})
    if not counts.get("nodes") or counts.get("changesets") or data.get("objects_ordered") is not True or data.get("multiple_versions") is not False:
        raise ValueError("PBF must contain nonempty ordered current OSM objects without multiple versions")
    extent = checked_bbox(data.get("bbox"))
    max_node_id=data.get("maxid",{}).get("nodes")
    if type(max_node_id) is not int or max_node_id<=0:raise ValueError("Invalid maximum OSM node ID")
    header_boxes = info.get("header", {}).get("boxes") or []
    if header_boxes:
        if len(header_boxes) != 1:
            raise ValueError("PBF declares ambiguous multiple region boxes")
        region = checked_bbox(header_boxes[0])
        if max(region[0], extent[0]) >= min(region[2], extent[2]) or max(region[1], extent[1]) >= min(region[3], extent[3]):
            raise ValueError("PBF header region does not intersect actual node extent")
        # Header is the operator/source-defined extract region; complete ways
        # can include member nodes outside it. Both extents are recorded.
        basis = "PBF header region (actual node extent verified)"
    else:
        region, basis = extent, "osmium actual node extent (header absent)"
    return {"sha256": actual, "pbf_bytes": size, "region_bbox": region,
            "actual_node_bbox": extent, "bbox_basis": basis, "counts": counts,"max_node_id":max_node_id,
            "replication_timestamp": _header_timestamp(info),
            "publisher_checksum_verified": False, "expected_sha256_verified": bool(expected)}


def merge_snapshots(old: Path, new: Path, output: Path,max_bytes=PBF_MAX_BYTES,deadline=None) -> dict:
    """Streaming union by OSM type+ID; latest version wins, equal-version
    conflicting semantics fail. A missing object is never a deletion."""
    import osmium
    type_order = {"n": 0, "w": 1, "r": 2}

    def key(obj):
        if obj.id <= 0 or not obj.visible:
            raise ValueError("Snapshot merge accepts only visible positive OSM IDs")
        return type_order[obj.type_str()], obj.id

    def semantic(obj):
        tags = tuple(sorted((t.k, t.v) for t in obj.tags))
        typ = obj.type_str()
        if typ == "n":
            geometry = (obj.location.x, obj.location.y) if obj.location.valid() else None
        elif typ == "w":
            geometry = tuple(n.ref for n in obj.nodes)
        else:
            geometry = tuple((m.type, m.ref, m.role) for m in obj.members)
        return tags, geometry

    a, b = iter(osmium.FileProcessor(str(old))), iter(osmium.FileProcessor(str(new)))
    left, right = next(a, None), next(b, None)
    stats = {"old_only": 0, "new_only": 0, "same_version_identical": 0, "newer_version": 0}
    last = None
    with osmium.SimpleWriter(str(output), overwrite=False) as writer:
        while left is not None or right is not None:
            lk, rk = key(left) if left is not None else None, key(right) if right is not None else None
            if right is None or left is not None and lk < rk:
                chosen, chosen_key = left, lk
                stats["old_only"] += 1
                writer.add(chosen)
                left = next(a, None)
            elif left is None or rk < lk:
                chosen, chosen_key = right, rk
                stats["new_only"] += 1
                writer.add(chosen)
                right = next(b, None)
            else:
                chosen_key = lk
                if left.version == right.version:
                    if semantic(left) != semantic(right):
                        raise ValueError(f"Conflicting same-version OSM {left.type_str()}{left.id}; use consistent extracts or replace")
                    stats["same_version_identical"] += 1
                    # Keep already stored metadata on semantically identical
                    # objects (providers may redact non-semantic metadata).
                    writer.add(left)
                else:
                    if left.version <= 0 or right.version <= 0:
                        raise ValueError("Overlapping objects have unknown versions; use consistent extracts or replace")
                    stats["newer_version"] += 1
                    writer.add(left if left.version > right.version else right)
                left, right = next(a, None), next(b, None)
            if last is not None and chosen_key <= last:
                raise ValueError("Duplicate/unsorted object during snapshot merge")
            last = chosen_key
            # SimpleWriter buffers its output; bound during writing and after
            # close, with an explicit size cap (never import a truncated file).
            if sum(stats.values()) % 10000 == 0:
                remaining(deadline)
                if output.exists() and output.stat().st_size>max_bytes:
                    raise ValueError("Merged PBF exceeds configured OSM_MAX_PBF_GIB; no partial import")
    remaining(deadline)
    regular(output,max_bytes)
    return stats



def required_pg_bytes(pbf_bytes, factor, floor_gib):
    # Preflight planning heuristic, not a filesystem quota. The full database
    # and render indexes can grow differently depending on geometry/tags.
    return max(pbf_bytes*factor,floor_gib*GIB)


def require_store_space(path,needed,reserve):
    available=shutil.disk_usage(path).free
    if available<needed+reserve:
        raise ValueError(f"Insufficient host store space: need {needed+reserve} bytes including reserve, available {available}")
    return available

def dem_tiles(bbox, max_tiles: int = 0) -> list[tuple[int, int, str]]:
    west, south, east, north = checked_dem_bbox(bbox)
    result = []
    for lat in range(math.floor(south), math.ceil(north)):
        for lon in range(math.floor(west), math.ceil(east)):
            name = f"Copernicus_DSM_COG_10_{'N' if lat >= 0 else 'S'}{abs(lat):02d}_00_{'E' if lon >= 0 else 'W'}{abs(lon):03d}_00_DEM"
            result.append((lat, lon, name))
    if not result or (max_tiles and len(result) > max_tiles):
        raise ValueError(f"DEM coverage needs {len(result)} 1° tiles; explicit DEM_MAX_TILES cap {max_tiles}. Set DEM_MAX_TILES=0, split region or use manual DEM")
    return result


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise urllib.error.HTTPError(req.full_url, code, "DEM redirect refused", headers, fp)


def dem_tile_url(name):
    if not re.fullmatch(r"Copernicus_DSM_COG_(?:10|30)_[NS]\d{2}_00_[EW]\d{3}_00_DEM", name):
        raise ValueError("Invalid fixed Copernicus tile key")
    root=COPERNICUS_GLO90_ROOT if name.startswith("Copernicus_DSM_COG_30_") else COPERNICUS_ROOT
    return f"{root}{name}/{name}.tif"


def glo90_key(primary):
    dem_tile_url(primary)
    if not primary.startswith("Copernicus_DSM_COG_10_"):raise ValueError("GLO-90 fallback requires a fixed GLO-30 key")
    return primary.replace("_COG_10_","_COG_30_",1)


class DEMObjectMissing(ValueError):
    """The authorized fixed object returned an actual HTTP404 to HEAD."""


def fallback_provenance(primary):
    return {"fallback_for":primary,"fallback_http_status":404,"dataset":"Copernicus GLO-90 public DSM","nominal_resolution_m":90}


def dem_tile_size(name, deadline=None):
    """Public fixed-key HEAD. No downloaded bytes unless all missing sizes fit."""
    req=urllib.request.Request(dem_tile_url(name),method="HEAD",headers={
        "User-Agent":"MapTileRenderGPU-regional-example/1","Accept-Encoding":"identity"})
    try:
        with urllib.request.build_opener(_NoRedirect()).open(req,timeout=remaining(deadline,30)) as response:
            length=int(response.headers.get("Content-Length","0"))
            if not 0<length<=DEM_TILE_MAX_BYTES:
                raise ValueError("DEM response Content-Length absent or exceeds per-object safety budget")
            return length
    except urllib.error.HTTPError as exc:
        # Only an actual missing fixed public object authorizes considering
        # the same-family 90m product. Permission, redirects, network and
        # service failures are not evidence that native coverage is absent.
        if exc.code==404:raise DEMObjectMissing(f"Public DEM tile {name} returned HTTP404") from exc
        raise ValueError(f"Public DEM tile {name} unavailable or invalid during size preflight; no partial DEM activated") from exc
    except (OSError,ValueError,urllib.error.URLError) as exc:
        raise ValueError(f"Public DEM tile {name} unavailable or invalid during size preflight; no partial DEM activated") from exc


def download_tile(name: str, target: Path, budget: int, deadline=None) -> dict:
    url=dem_tile_url(name)
    opener = urllib.request.build_opener(_NoRedirect())
    digest = hashlib.sha256()
    size = 0
    cap = min(DEM_TILE_MAX_BYTES, budget)
    if cap <= 0 or shutil.disk_usage(target.parent).free < cap + 64 * 1024**2:
        raise ValueError("Insufficient bounded DEM download disk budget")
    created = False
    started = time.monotonic()
    next_progress = started + 10
    try:
        req = urllib.request.Request(url, headers={"User-Agent": "MapTileRenderGPU-regional-example/1", "Accept-Encoding": "identity"})
        # The socket timeout bounds lack of network progress, not the total
        # transfer time. Only the operator's whole-job deadline limits a
        # healthy stream. read1 returns buffered data or one underlying read:
        # read(1MiB) could conceal a slow trickle well past that deadline.
        with opener.open(req, timeout=remaining(deadline,30)) as resp:
            length = int(resp.headers.get("Content-Length", "0"))
            if not 0 < length <= cap or resp.headers.get("Transfer-Encoding"):
                raise ValueError("DEM response Content-Length absent, ambiguous or exceeds cap")
            etag = resp.headers.get("ETag")
            with target.open("xb") as out:
                created = True
                while True:
                    remaining(deadline)
                    chunk = resp.read1(1024 * 1024)
                    remaining(deadline)
                    if not chunk:break
                    size += len(chunk)
                    if size > length:
                        raise ValueError("DEM download exceeds advertised byte count")
                    digest.update(chunk)
                    out.write(chunk)
                    now = time.monotonic()
                    if now >= next_progress:
                        print(f"DEM downloading {name}: {size}/{length} bytes ({100*size/length:.0f}%), {size/max(now-started,1):.0f} B/s",flush=True)
                        next_progress = now + 10
                if size != length:
                    raise ValueError("Incomplete DEM download")
    except (OSError, ValueError, urllib.error.URLError, http.client.HTTPException) as exc:
        # Do not remove any pre-existing file that we failed to create.
        if created:target.unlink(missing_ok=True)
        if isinstance(exc, TimeoutError) or isinstance(getattr(exc,"reason",None),TimeoutError):
            if deadline is not None and time.monotonic() >= deadline:
                raise TimeoutError(f"Regional import exhausted configured wall-clock budget while downloading {name}; completed DEM tiles retained") from exc
            raise ValueError(f"Public DEM tile {name} network timeout (no read progress); completed DEM tiles retained; retry safely") from exc
        raise ValueError(f"Public DEM tile {name} unavailable or invalid; provide manual DEM or explicitly disable relief") from exc

    return {"url": url, "bytes": size, "sha256": digest.hexdigest(), "etag": etag,
            "checksum_basis": "SHA256 of downloaded bytes, not a publisher-signed checksum"}



def _safe_cache_dir(path):
    if path.is_symlink() or (path.exists() and not path.is_dir()):
        raise ValueError("DEM cache path must be a physical directory")
    path.mkdir(exist_ok=True)
    return path


def cached_dem_record(directory, name, lat, lon, deadline=None, validator=None):
    """Only atomically published cache entries with ledger and correct native tile."""
    if directory.is_symlink() or not directory.is_dir():
        raise ValueError(f"DEM cache entry {name} is not a physical directory")
    target=directory/"source.tif"
    ledger=directory/"source.json"
    regular(ledger,16*1024)
    record=json.loads(ledger.read_text())
    if not isinstance(record,dict) or record.get("url")!=dem_tile_url(name):
        raise ValueError(f"Invalid cached DEM provenance for {name}")
    size=regular(target,DEM_TILE_MAX_BYTES)
    if record.get("bytes")!=size or record.get("sha256")!=sha256(target,deadline):
        raise ValueError(f"Cached DEM checksum mismatch for {name}; preserve and inspect cache")
    is_glo90=name.startswith("Copernicus_DSM_COG_30_")
    if is_glo90:
        primary=name.replace("_COG_30_","_COG_10_",1)
        if any(record.get(k)!=v for k,v in fallback_provenance(primary).items()):
            raise ValueError(f"Invalid cached GLO-90 fallback provenance for {name}; preserve and inspect cache")
    if validator is not None:validator(target,DEM_TILE_MAX_BYTES,(lat,lon))
    else:
        ds=_physical_dem(target,DEM_TILE_MAX_BYTES,(lat,lon))
        # AWS documented COG products have 3600 or 1200 latitude samples
        # and latitude-dependent longitude spacing; do not label a mislabeled
        # or unrelated TIFF as the authorized native product.
        h=1200 if is_glo90 else 3600;latitude=abs(lat+0.5)
        factor=1 if latitude<50 else 1.5 if latitude<60 else 2 if latitude<70 else 3 if latitude<80 else 5 if latitude<85 else 10
        w=int(h/factor);gt=ds.GetGeoTransform()
        if ds.RasterXSize!=w or ds.RasterYSize!=h or abs(gt[1]*w-1.)>1.e-6 or abs(-gt[5]*h-1.)>1.e-6:
            raise ValueError(f"Copernicus native grid does not match product/latitude for {name}")
        ds=None
    return target,record


def acquire_dem_tiles(bbox,cache,settings,deadline=None,reserve=0,
                      downloader=download_tile,size_probe=dem_tile_size,validator=None):
    """Two-pass capacity preflight; one network request/download at a time.
    Cache is outside generation folders in imports, so completed raw native
    tiles survive an interrupted job. Only complete validated entries publish.
    """
    if settings.get("copernicus_license") is not True:raise ValueError(DEM_LICENCE_NOT_ACCEPTED)
    cache=_safe_cache_dir(cache)
    tiles=dem_tiles(bbox,settings.get("max_tiles",0))
    records={};missing=[];needed=0;total=0;fallbacks=0
    for lat,lon,name in tiles:
        remaining(deadline)
        chosen=name;entry=cache/chosen
        alternate=glo90_key(name)
        # Preserve a previously verified fallback for deterministic offline
        # resumes and artifact reconciliation; native and fallback tiles have
        # different fixed keys and neither can overwrite the other.
        if not (entry.exists() or entry.is_symlink()) and ((cache/alternate).exists() or (cache/alternate).is_symlink()):
            chosen=alternate;entry=cache/chosen
        if entry.exists() or entry.is_symlink():
            path,record=cached_dem_record(entry,chosen,lat,lon,deadline,validator)
            records[name]=(path,record)
            total+=record["bytes"]
        else:
            try:size=size_probe(chosen,deadline)
            except DEMObjectMissing:
                if chosen!=name:raise
                chosen=alternate
                try:size=size_probe(chosen,deadline)
                except DEMObjectMissing as exc:
                    raise ValueError(f"No public elevation for {name}: both GLO-30 and GLO-90 returned HTTP404; no partial DEM activated; use a licensed local DEM") from exc
                print(f"Public GLO-30 {name} HTTP404; planned real GLO-90 {chosen} (nominal 90m, not 30m)",flush=True)
            if type(size) is not int or not 0<size<=DEM_TILE_MAX_BYTES:
                raise ValueError(f"Invalid source size for {chosen}")
            needed+=size;total+=size
            missing.append((lat,lon,name,chosen,size))
        fallbacks+=int(chosen!=name)
    budget=settings.get("download_max_bytes",0)
    if budget and total>budget:
        raise ValueError(f"DEM source plan requires {total} bytes; explicit DEM_DOWNLOAD_MAX_GIB budget {budget} bytes")
    # Available space already excludes cached files. Reserve vector store and
    # derived DEM workspace; check again before each sequential transfer.
    workspace=reserve+DEM_RENDER_RESERVE_BYTES
    require_store_space(cache,needed,workspace)
    print(f"DEM source preflight: {len(tiles)} geographic cells ({len(tiles)-fallbacks} GLO-30, {fallbacks} GLO-90), {len(missing)} missing, "
          f"{total} bytes total, {needed} bytes to download; {workspace} bytes reserved",flush=True)
    for lat,lon,name,chosen,size in missing:
        remaining(deadline)
        require_store_space(cache,needed,workspace)
        with tempfile.TemporaryDirectory(prefix=".download-",dir=cache) as temp:
            stage=Path(temp)/chosen
            stage.mkdir()
            path=stage/"source.tif"
            record=(downloader(chosen,path,size,deadline=deadline) if downloader is download_tile
                    else downloader(chosen,path,size))
            if record.get("bytes")!=size or regular(path,DEM_TILE_MAX_BYTES)!=size:
                raise ValueError(f"DEM source size changed since preflight for {chosen}; retry safely")
            if chosen!=name:record={**record,**fallback_provenance(name)}
            write_json(stage/"source.json",record)
            cached_dem_record(stage,chosen,lat,lon,deadline,validator)
            # Atomic directory publish on the same filesystem. Never overwrite
            # an approved usable tile or nonempty prior cache entry.
            entry=cache/chosen
            if entry.exists() or entry.is_symlink():
                raise ValueError(f"DEM cache entry appeared during download: {chosen}; retry safely")
            stage.rename(entry)
            records[name]=(entry/"source.tif",record)
        needed-=size
    return [records[name] for _,_,name in tiles]


def utm_epsg(bbox):
    west,south,east,north = bbox
    zone = min(60, max(1, int(((west + east) / 2 + 180) // 6) + 1))
    return (32600 if (south + north) / 2 >= 0 else 32700) + zone


def _gdal():
    from osgeo import gdal, osr
    gdal.UseExceptions()
    gdal.SetConfigOption("GDAL_NUM_THREADS", "1")
    gdal.SetConfigOption("GDAL_CACHEMAX", "64")
    gdal.SetConfigOption("PROJ_NETWORK", "OFF")
    gdal.SetConfigOption("GDAL_PAM_ENABLED", "NO")
    gdal.SetConfigOption("GDAL_DISABLE_READDIR_ON_OPEN", "EMPTY_DIR")
    return gdal, osr


def _physical_dem(path, maximum, expected_tile=None):
    gdal, osr = _gdal()
    regular(path, maximum)
    with path.open("rb") as stream:
        if stream.read(4) not in (b"II*\0", b"MM\0*", b"II+\0", b"MM\0+"):
            raise ValueError("DEM input must be physical GeoTIFF")
    ds = gdal.OpenEx(str(path), gdal.OF_RASTER | gdal.OF_READONLY, allowed_drivers=["GTiff"])
    if ds is None or ds.RasterCount != 1 or ds.GetSpatialRef() is None or not ds.GetSpatialRef().ExportToWkt():
        raise ValueError("DEM must be one-band georeferenced GeoTIFF")
    if ds.RasterXSize * ds.RasterYSize > 100_000_000 or ds.GetGeoTransform(can_return_null=True) is None:
        raise ValueError("DEM input dimensions/geotransform out of bounds")
    if expected_tile is not None:
        lat,lon = expected_tile
        srs=ds.GetSpatialRef(); srs.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
        wgs=osr.SpatialReference(); wgs.ImportFromEPSG(4326); wgs.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
        if not srs.IsSame(wgs):
            raise ValueError("Copernicus source tile is not WGS84")
        gt=ds.GetGeoTransform()
        x2=gt[0]+gt[1]*ds.RasterXSize; y2=gt[3]+gt[5]*ds.RasterYSize
        if gt[1]<=0 or gt[5]>=0 or gt[2]!=0 or gt[4]!=0 or max(abs(gt[0]-lon),abs(gt[3]-(lat+1)),abs(x2-(lon+1)),abs(y2-lat))>0.003:
            raise ValueError("Copernicus source tile georeference conflicts with expected 1° grid")
    return ds


def _projected_bounds(bbox, epsg):
    _,osr=_gdal()
    src=osr.SpatialReference();src.ImportFromEPSG(4326);src.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    dst=osr.SpatialReference();dst.ImportFromEPSG(epsg);dst.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    tr=osr.CoordinateTransformation(src,dst)
    w,s,e,n=bbox
    points=[tr.TransformPoint(x,y) for i in range(17) for x,y in
            ((w+(e-w)*i/16,s),(w+(e-w)*i/16,n),(w,s+(n-s)*i/16),(e,s+(n-s)*i/16))]
    return [min(p[0] for p in points),min(p[1] for p in points),max(p[0] for p in points),max(p[1] for p in points)]


def _run_vector(args, limit=VECTOR_MAX_BYTES):
    def cap():
        resource.setrlimit(resource.RLIMIT_FSIZE, (limit, limit))
    subprocess.run([str(x) for x in args],check=True,timeout=300,preexec_fn=cap)


def _legacy_contours_from_dem(dem: Path, data: Path, interval: int):
    result=[]
    for stem,step in (("contours",interval),("index-contours",interval*5)):
        projected=data/(stem+"-metric.geojson")
        final=data/(stem+".geojson")
        _run_vector(["gdal_contour","-q","-i",step,"-a","ELEV","-f","GeoJSON",dem,projected],VECTOR_MAX_BYTES*2)
        _run_vector(["ogr2ogr","-f","GeoJSON","-t_srs","EPSG:4326","-lco","RFC7946=YES",final,projected])
        projected.unlink()
        regular(final,VECTOR_MAX_BYTES)
        count=len(json.loads(final.read_text())["features"])
        if count:
            result.append((stem,count))
        else:
            final.unlink()
    return dict(result)


def contour_file_suffix(storage):
    if storage == CONTOUR_STORAGE:return ".fgb"
    if storage == LEGACY_CONTOUR_STORAGE:return ".geojson"
    raise ValueError("Unknown managed contour storage format")


def contours_from_dem(dem: Path, data: Path, interval: int, storage=CONTOUR_STORAGE,
                      deadline=None, reserve=0):
    """Complete original contour geometry (no simplification or thinning).
    Stream the derived metric DEM directly into compact FlatGeobuf without
    building its redundant in-memory spatial index. The generation's GiST
    indexed PostGIS tables are the rendering source. Only available disk
    space/reserve and the import deadline limit the new artifact size.
    """
    if storage == LEGACY_CONTOUR_STORAGE:
        # Keep the byte-identical old recipe for missing artifact repair.
        return _legacy_contours_from_dem(dem,data,interval)
    contour_file_suffix(storage)
    from osgeo import ogr
    ogr.UseExceptions()
    result={}
    for stem,step in (("contours",interval),("index-contours",interval*5)):
        final=data/(stem+".fgb")
        if final.exists() or final.is_symlink():raise ValueError("Contour staging path already exists")
        limit=min(CONTOUR_FILE_MAX_BYTES,require_store_space(data,1,reserve)-reserve)
        def cap():resource.setrlimit(resource.RLIMIT_FSIZE,(limit,limit))
        # Writing the final binary format directly avoids both the 16-MiB
        # metric JSON intermediate and 8-MiB WGS84 JSON output.
        try:
            subprocess.run(["gdal_contour","-q","-i",str(step),"-a","ELEV","-f","FlatGeobuf",
                            "-lco","SPATIAL_INDEX=NO",str(dem),str(final)],check=True,
                            timeout=remaining(deadline),preexec_fn=cap)
        except subprocess.CalledProcessError as exc:
            if exc.returncode==-signal.SIGXFSZ:
                raise ValueError("Complete contour output exceeded available host store space; free disk while retaining DEM cache") from exc
            raise
        regular(final,limit)
        dataset=ogr.Open(str(final),0)
        if dataset is None or dataset.GetLayerCount()!=1:
            raise ValueError("Generated contour file could not be opened")
        layer=dataset.GetLayer()
        count=layer.GetFeatureCount()
        layer=dataset=None
        if count<0:raise ValueError("Generated contour feature count unavailable")
        if count:
            result[stem]=count
            print(f"Generated complete {stem}: {count} lines, {final.stat().st_size} bytes (FlatGeobuf; PostGIS spatial index on import)",flush=True)
        else:final.unlink()
        remaining(deadline)
    return result


def sampled_heights(dem: Path, target: Path, bbox) -> int:
    import numpy as np
    gdal,osr=_gdal()
    ds=gdal.Open(str(dem));band=ds.GetRasterBand(1);a=band.ReadAsArray()
    good=np.isfinite(a)&(a!=band.GetNoDataValue())
    stride=max(1,math.ceil(max(a.shape)/24))
    src=ds.GetSpatialRef();src.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    dst=osr.SpatialReference();dst.ImportFromEPSG(4326);dst.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    tr=osr.CoordinateTransformation(src,dst);gt=ds.GetGeoTransform();features=[]
    for y in range(0,a.shape[0],stride):
        for x in range(0,a.shape[1],stride):
            block=a[y:y+stride,x:x+stride];mask=good[y:y+stride,x:x+stride]
            if not np.any(mask):continue
            yy,xx=np.unravel_index(np.argmax(np.where(mask,block,-np.inf)),block.shape)
            px,py=gdal.ApplyGeoTransform(gt,x+int(xx)+.5,y+int(yy)+.5)
            lon,lat,_=tr.TransformPoint(px,py)
            if not (bbox[0]<=lon<=bbox[2] and bbox[1]<=lat<=bbox[3]):continue
            features.append({"type":"Feature","properties":{"ELEV":round(float(block[yy,xx])),
                "basis":"maximum DSM sample in grid window"},"geometry":{"type":"Point","coordinates":[lon,lat]}})
    write_json(target,{"type":"FeatureCollection","features":features})
    return len(features)


def native_dem_cog(paths, bbox, data, work, deadline=None, reserve=0):
    """Materialize an independent physical, window-readable source raster.

    Inputs are the exact verified native Copernicus tiles already acquired by
    prepare_dem. A private VRT is only a build plan; the published generation
    contains no VRT, external overview or arbitrary source references. Keep the
    finest source grid in each dimension and nearest samples (no new measured
    detail where the native horizontal spacing is coarser at other latitudes).
    """
    remaining(deadline)
    gdal,_=_gdal()
    spacing=[]
    for path in paths:
        src=_physical_dem(Path(path),DEM_TILE_MAX_BYTES)
        gt=src.GetGeoTransform();spacing.append((abs(gt[1]),abs(gt[5])));src=None
    if not spacing:raise ValueError("No native terrain source tiles")
    plan=work/"native-mosaic.vrt";crop=work/"native-crop.vrt";target=data/"dem-native.tif"
    if target.exists() or target.is_symlink():raise ValueError("Native DEM output already exists; preserve generation")
    # The source raster grid is authoritative: crop via a nearest-neighbor
    # pixel window on the assembled grid, not a resampled metric rectangle.
    mosaic=gdal.BuildVRT(str(plan),paths,resolution="highest",resampleAlg="nearest",VRTNodata=-9999,strict=True)
    if mosaic is None:raise ValueError("Could not plan native DEM mosaic")
    west,south,east,north=bbox
    origin_x,dx,_,origin_y,_,dy=mosaic.GetGeoTransform()
    if dx<=0 or dy>=0:raise ValueError("Invalid native mosaic grid")
    # GDAL projWin may round inward on older versions. Explicit integer
    # source window snaps all sides OUTWARD to the existing native lattice.
    x0=math.floor((west-origin_x)/dx+1.e-9);x1=math.ceil((east-origin_x)/dx-1.e-9)
    y0=math.floor((north-origin_y)/dy+1.e-9);y1=math.ceil((south-origin_y)/dy-1.e-9)
    # A tiny AOI still needs a 3×3 physical neighborhood for the window
    # renderer; expansion means actual adjacent cells (nodata if absent),
    # not creation of finer samples.
    x1=max(x1,x0+3);y1=max(y1,y0+3)
    clipped=gdal.Translate(str(crop),mosaic,format="VRT",srcWin=[x0,y0,x1-x0,y1-y0],resampleAlg="nearest",outputType=gdal.GDT_Float32)
    mosaic=None
    if clipped is None:raise ValueError("Could not plan native DEM crop")
    w,h=clipped.RasterXSize,clipped.RasterYSize
    if not 3<=w<=DEM_NATIVE_MAX_DIMENSION or not 3<=h<=DEM_NATIVE_MAX_DIMENSION or w*h>DEM_NATIVE_MAX_CELLS:
        raise ValueError("Native DEM exceeds existing local window raster dimensions/cells; split region explicitly")
    gt=clipped.GetGeoTransform();levels=0;cells=w*h;ow,oh=w,h
    while ow*oh>DEM_NATIVE_COARSE_CELLS:
        ow=(ow+1)//2;oh=(oh+1)//2;levels+=1;cells+=ow*oh
    # Peak bound includes uncompressed full Float32 and overview pyramid,
    # a second complete working/output copy and TIFF metadata headroom.
    require_store_space(data,2*cells*4+64*1024**2,reserve+DEM_RENDER_RESERVE_BYTES)
    clipped.GetRasterBand(1).SetUnitType("m")
    def progress(_fraction,_message,_data):
        return 1 if deadline is None or time.monotonic()<deadline else 0
    old_tmp=gdal.GetConfigOption("CPL_TMPDIR")
    try:
        gdal.SetConfigOption("CPL_TMPDIR",str(work))
        output=gdal.Translate(str(target),clipped,format="COG",outputType=gdal.GDT_Float32,
            creationOptions=["COMPRESS=DEFLATE","PREDICTOR=FLOATING_POINT","BLOCKSIZE=512","BIGTIFF=IF_SAFER",
                "NUM_THREADS=1",
                # GDAL 3.10 returns no dataset for IGNORE_EXISTING +
                # OVERVIEW_COUNT=0 on crops larger than one COG block.
                # NONE is the explicit zero-overview contract.
                "OVERVIEWS=IGNORE_EXISTING" if levels else "OVERVIEWS=NONE",
                "OVERVIEW_RESAMPLING=AVERAGE",f"OVERVIEW_COUNT={levels}"],callback=progress)
        if output is None:raise ValueError("Could not materialize native terrain COG")
        output=None
    finally:
        clipped=None;gdal.SetConfigOption("CPL_TMPDIR",old_tmp)
    remaining(deadline);regular(target,DEM_NATIVE_MAX_BYTES)
    with target.open("rb") as f:
        if f.read(4) not in (b"II*\0",b"MM\0*",b"II+\0",b"MM\0+"):raise ValueError("Native DEM is not physical TIFF")
    check=gdal.OpenEx(str(target),gdal.OF_RASTER|gdal.OF_READONLY,allowed_drivers=["GTiff"])
    if check is None or check.RasterCount!=1 or check.RasterXSize!=w or check.RasterYSize!=h or check.GetGeoTransform()!=gt or check.GetMetadataItem("LAYOUT","IMAGE_STRUCTURE")!="COG":
        raise ValueError("Native DEM COG grid/physical file validation failed")
    band=check.GetRasterBand(1)
    if band.DataType!=gdal.GDT_Float32 or band.GetNoDataValue()!=-9999 or band.GetUnitType()!="m" or band.GetOverviewCount()!=levels or band.GetScale() not in (None,1.) or band.GetOffset() not in (None,0.):
        raise ValueError("Native DEM COG numeric metre/nodata/overview validation failed")
    if len(check.GetFileList())!=1:raise ValueError("Native DEM must not depend on external files")
    if levels:
        small=band.GetOverview(levels-1)
        if small.XSize*small.YSize>DEM_NATIVE_COARSE_CELLS:raise ValueError("Native DEM coarse internal overview missing")
        small=None
    band=None;check=None
    grid_bbox=[gt[0],gt[3]+h*gt[5],gt[0]+w*gt[1],gt[3]]
    # Match the existing coarse-DSM approximation guard: at high latitude
    # the finest mosaic spacing can yield <10 m projected sample spacing
    # even where real source samples are coarser. Keep strict DSM then rather
    # than asking the renderer for an inadmissible approximate grounding.
    def distance(a,b):
        a,b=[tuple(map(math.radians,p)) for p in (a,b)]
        q=math.sin((b[1]-a[1])/2)**2+math.cos(a[1])*math.cos(b[1])*math.sin((b[0]-a[0])/2)**2
        return 2*6371008.8*math.asin(math.sqrt(max(0.,min(1.,q))))
    w0,s0,e0,n0=grid_bbox
    nominal=min(distance((w0,n0),(w0,s0))/h,distance((e0,n0),(e0,s0))/h,distance((w0,n0),(e0,n0))/w,distance((w0,s0),(e0,s0))/w)
    return {"path":"raster/dem-native.tif","grid_size":[w,h],"grid_spacing_degrees":[gt[1],-gt[5]],
            "source_spacing_degrees":{"x":[min(p[0] for p in spacing),max(p[0] for p in spacing)],"y":[min(p[1] for p in spacing),max(p[1] for p in spacing)]},
            "grid_bbox":grid_bbox,"overview_count":levels, "allow_approximate_grounding":nominal>=10.,
            "source_sampling":"nearest; finer output cells do not imply extra measured detail", "overview_sampling":"average", "surface_kind":"dsm", "vertical_datum":"EGM2008"}

def prepare_dem(bbox, data: Path, settings: dict, manual: Path | None = None, downloader=download_tile,deadline=None,cache_dir=None,reserve=0,size_probe=dem_tile_size,make_native=True,contour_storage=CONTOUR_STORAGE) -> dict:
    remaining(deadline)
    mode=settings["dem_mode"]
    if mode=="off":
        return {"mode":"off","reason":"explicitly disabled by operator"}
    checked_dem_bbox(bbox)
    gdal,osr=_gdal()
    work=data/"dem-work";work.mkdir()
    sources=[];paths=[]
    if mode=="auto":
        if not settings["copernicus_license"]:
            raise ValueError("Accept Copernicus GLO30 licence explicitly or use manual/off DEM mode")
        for path,source in acquire_dem_tiles(bbox,cache_dir or (work/"native"),settings,deadline,reserve,
                                             downloader,size_probe):
            paths.append(str(path));sources.append(source)
    elif mode=="manual":
        if manual is None:
            raise ValueError("DEM_MODE=manual requires a GeoTIFF in DEM_DIRECTORY")
        ds=_physical_dem(manual,DEM_TOTAL_MAX_BYTES)
        paths=[str(manual)]
        sources=[{"file":manual.name,"sha256":sha256(manual),"bytes":manual.stat().st_size,
                  "attribution":settings["manual_attribution"]}]
    else:
        raise ValueError("DEM_MODE must be auto, manual or off")
    vrt=work/"mosaic.vrt"
    mixed_fallback=mode=="auto" and any(s.get("nominal_resolution_m")==90 for s in sources)
    # GDAL VRT uses later source priority at overlaps. Put fallback first so
    # the original GLO30 always wins when both real grids cover a border.
    mosaic_paths=([p for p,s in zip(paths,sources) if s.get("nominal_resolution_m")==90]+[p for p,s in zip(paths,sources) if s.get("nominal_resolution_m")!=90]) if mixed_fallback else paths
    if mode=="auto":
        # Preserve the old all-GLO30 derived recipe byte-for-byte. In a mixed
        # mosaic avoid resampling the fine source down to an averaged grid
        # before the independently bounded metric rendering warp.
        ds=gdal.BuildVRT(str(vrt),mosaic_paths,resolution="highest",resampleAlg="nearest") if mixed_fallback else gdal.BuildVRT(str(vrt),paths)
        if ds is None:raise ValueError("Could not build real elevation mosaic")
        ds=None;input_path=str(vrt)
    else:
        input_path=paths[0]
    remaining(deadline)
    epsg=utm_epsg(bbox);bounds=_projected_bounds(bbox,epsg)
    resolution=settings["resolution_m"]
    # A purely GLO90 region has no 30m source samples to preserve. Only a
    # mixed region needs a fine derived grid for its available GLO30 data.
    if mixed_fallback and all(s.get("nominal_resolution_m")==90 for s in sources):
        resolution=max(resolution,90)
        if resolution>settings["resolution_m"]:print(f"GLO-90-only source: derived DEM resolution {resolution}m, not synthetic 30m detail",flush=True)
    # Preserve the manual file's approximate native resolution (never
    # advertise upsampled DEM pixels as extra measured detail).
    if mode=="manual":
        src=_physical_dem(manual,DEM_TOTAL_MAX_BYTES);gt=src.GetGeoTransform()
        srs=src.GetSpatialRef();srs.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
        dst=osr.SpatialReference();dst.ImportFromEPSG(epsg);dst.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
        tr=osr.CoordinateTransformation(srs,dst)
        center=(src.RasterXSize/2,src.RasterYSize/2)
        pts=[tr.TransformPoint(*gdal.ApplyGeoTransform(gt,*p)) for p in
             (center,(center[0]+1,center[1]),(center[0],center[1]+1))]
        native=max(math.hypot(pts[i][0]-pts[0][0],pts[i][1]-pts[0][1]) for i in (1,2))
        if not math.isfinite(native) or native<=0:raise ValueError("Invalid manual DEM pixel spacing")
        resolution=max(resolution,math.ceil(native))
    width,height=bounds[2]-bounds[0],bounds[3]-bounds[1]
    requested_resolution=resolution
    while math.ceil(width/resolution)*math.ceil(height/resolution)>DEM_MAX_CELLS:
        resolution+=max(1,requested_resolution)
    if resolution>requested_resolution:
        print(f"DEM derived mosaic resolution: {resolution}m (requested {requested_resolution}m); "
              f"native source tiles preserved in cache, bounded mosaic grid {DEM_MAX_CELLS} cells",flush=True)
    dem=data/"dem.tif"
    warped=gdal.Warp(str(dem),input_path,format="GTiff",dstSRS=f"EPSG:{epsg}",outputBounds=bounds,
        xRes=resolution,yRes=resolution,resampleAlg="bilinear",dstNodata=-9999,outputType=gdal.GDT_Float32,
        creationOptions=["TILED=YES","COMPRESS=DEFLATE","PREDICTOR=3"],multithread=False)
    if warped is None:raise ValueError("Could not warp real elevation data")
    import numpy as np
    a=warped.GetRasterBand(1).ReadAsArray();valid=np.isfinite(a)&(a!=-9999)
    # The metric rectangle can extend beyond the geographic AOI at the
    # corners. Test actual AOI cells only; missing real DEM within it fails.
    gt=warped.GetGeoTransform(); src=warped.GetSpatialRef();src.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    wgs=osr.SpatialReference();wgs.ImportFromEPSG(4326);wgs.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    # Mask requested geographic polygon in projected CRS using the same edge samples.
    from osgeo import ogr
    tr=osr.CoordinateTransformation(wgs,src)
    w,s,e,n=bbox
    ring=ogr.Geometry(ogr.wkbLinearRing)
    for i in range(17):
        x,y,_=tr.TransformPoint(w+(e-w)*i/16,s);ring.AddPoint(x,y)
    for i in range(1,17):
        x,y,_=tr.TransformPoint(e,s+(n-s)*i/16);ring.AddPoint(x,y)
    for i in range(1,17):
        x,y,_=tr.TransformPoint(e-(e-w)*i/16,n);ring.AddPoint(x,y)
    for i in range(1,17):
        x,y,_=tr.TransformPoint(w,n-(n-s)*i/16);ring.AddPoint(x,y)
    ring.CloseRings();poly=ogr.Geometry(ogr.wkbPolygon);poly.AddGeometry(ring)
    vector=ogr.GetDriverByName("Memory").CreateDataSource("aoi")
    lyr=vector.CreateLayer("aoi",src,ogr.wkbPolygon);feat=ogr.Feature(lyr.GetLayerDefn());feat.SetGeometry(poly);lyr.CreateFeature(feat)
    mask_ds=gdal.GetDriverByName("MEM").Create("",warped.RasterXSize,warped.RasterYSize,1,gdal.GDT_Byte)
    mask_ds.SetGeoTransform(gt);mask_ds.SetProjection(src.ExportToWkt());gdal.RasterizeLayer(mask_ds,[1],lyr,burn_values=[1])
    inside=mask_ds.ReadAsArray().astype(bool)
    count=int(np.count_nonzero(inside))
    coverage=float(np.count_nonzero(valid&inside)/count) if count else 0
    # Permit <=0.5% missing edge pixels caused by warp/georeferencing, but
    # no unavailable source tile or major interior gap is fabricated.
    if coverage<0.995 or not np.any(valid&inside):
        raise ValueError(f"DEM does not cover region ({coverage:.2%}); do not create fake relief")
    value_range=[float(a[valid&inside].min()),float(a[valid&inside].max())]
    a[~inside]=-9999
    warped.GetRasterBand(1).WriteArray(a);warped.FlushCache()
    warped=None
    del a,valid,inside
    subprocess.run(["gdaldem","color-relief",str(dem),str(HERE/"relief-colors.txt"),str(data/"relief.tif"),"-alpha","-q","-co","TILED=YES","-co","COMPRESS=DEFLATE"],check=True,timeout=300)
    contour_counts=contours_from_dem(dem,data,settings["contour_interval_m"],contour_storage,deadline,reserve)
    height_count=sampled_heights(dem,data/"heights.geojson",bbox)
    native=native_dem_cog(mosaic_paths,bbox,data,work,deadline,reserve) if mode=="auto" and make_native else None
    remaining(deadline)
    result={"mode":mode,"sources":sources,"target_epsg":epsg,"resolution_m":resolution,
            "requested_resolution_m":settings["resolution_m"],"coverage_fraction":coverage,
            "value_range_m":value_range,"contour_interval_m":settings["contour_interval_m"],
            "contour_counts":contour_counts,"height_samples":height_count,
            "model":"Copernicus GLO30 public 2021 DSM" if mode=="auto" else "operator-supplied DEM"}
    if contour_storage!=LEGACY_CONTOUR_STORAGE:result["contour_storage"]=contour_storage
    if native is not None:result["native_terrain"]=native
    if mixed_fallback:
        result["model"]=("Copernicus GLO-90 public 2021 DSM (GLO-30 unavailable; EGM2008)" if all(s.get("nominal_resolution_m")==90 for s in sources) else "Copernicus GLO-30 public 2021 DSM with GLO-90 public missing-cell fallback (EGM2008)")
        result["source_resolution_summary"]={"glo30_tiles":sum(s.get("nominal_resolution_m")!=90 for s in sources),"glo90_tiles":sum(s.get("nominal_resolution_m")==90 for s in sources),"nominal_resolution_m":[30,90],"source_tiles":[]}
        if result["source_resolution_summary"]["glo30_tiles"]==0:result["source_resolution_summary"]["nominal_resolution_m"]=[90]
        for path,source in zip(paths,sources):
            tile=_physical_dem(Path(path),DEM_TILE_MAX_BYTES);gt=tile.GetGeoTransform()
            result["source_resolution_summary"]["source_tiles"].append({"url":source["url"],"sha256":source["sha256"],"nominal_resolution_m":source.get("nominal_resolution_m",30),"source_spacing_degrees":[gt[1],-gt[5]]});tile=None
    shutil.rmtree(work)
    remaining(deadline)
    return result
