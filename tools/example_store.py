#!/usr/bin/env python3
"""Prepare immutable example asset copies and an exact dated OSM source.

No Docker or database writes. Existing user resources never get overwritten.
Remote download is restricted to the one reviewed public Geofabrik archive.
"""
from __future__ import annotations
import argparse
import errno
import hashlib
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
import time
import urllib.error
import urllib.request

DEFAULT_NAME = "north-caucasus-fed-district-261229.osm.pbf"
DEFAULT_URL = "https://download.geofabrik.de/russia/north-caucasus-fed-district/" + DEFAULT_NAME
DEFAULT_MD5 = "6156c2f84bee80193ef752e6fa86bd2a"
DEFAULT_BYTES = 130332838
CHUNK = 1024 * 1024
MAX_ASSET_BYTES = 8 * 1024 * 1024
MAX_ASSETS = 256
MAX_ASSET_TOTAL = 32 * 1024 * 1024


class StoreError(RuntimeError):
    pass


def _safe_path(base: Path, relative: str) -> Path:
    rel = Path(relative)
    if rel.is_absolute() or not rel.parts or any(p in ("", ".", "..") for p in rel.parts):
        raise StoreError("Invalid asset path in bundled manifest")
    path = base
    for part in rel.parts:
        path = path / part
        if path.is_symlink():
            raise StoreError("Example store/source symlinks are not allowed")
    return path


def _sha(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as f:
        while block := f.read(CHUNK):
            digest.update(block)
    return digest.hexdigest()


def _publish(temp: Path, destination: Path) -> bool:
    """Publish an already complete file atomically, never overwrite a race winner."""
    try:
        os.link(temp, destination, follow_symlinks=False)
        return True
    except FileExistsError:
        return False
    except OSError as e:
        # Windows rename is no-replace. Linux renameat2 with RENAME_NOREPLACE
        # is another atomic path for bind filesystems where links are disabled.
        try:
            if os.name == "nt":
                os.rename(temp, destination)
                return True
            if sys.platform.startswith("linux"):
                import ctypes
                libc = ctypes.CDLL(None, use_errno=True)
                renameat2 = libc.renameat2
                renameat2.argtypes = (ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint)
                renameat2.restype = ctypes.c_int
                if renameat2(-100, os.fsencode(temp), -100, os.fsencode(destination), 1) == 0:
                    return True
                if ctypes.get_errno() == errno.EEXIST:
                    return False
        except FileExistsError:
            return False
        except (OSError, AttributeError):
            pass
        raise StoreError("Filesystem cannot safely publish a file without replacement; copy the file manually") from e


def _entries(root: Path):
    store = _safe_path(root, "examples/store")
    manifest_path = _safe_path(store, "asset-manifest.json")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    if manifest.get("schema") != 1 or not isinstance(manifest.get("assets"), list):
        raise StoreError("Unsupported example asset manifest")
    count = total = 0
    destinations = set()
    for group in manifest["assets"]:
        source = _safe_path(root, group["source"])
        target = _safe_path(store, group["destination"])
        if source.is_file():
            pairs = [(source, target)]
        elif source.is_dir():
            names = set(group.get("files", []))
            for pattern in group.get("patterns", []):
                # Only reviewed direct children, not recursive traversal.
                if "/" in pattern or "\\" in pattern or ".." in pattern:
                    raise StoreError("Invalid asset glob")
                names.update(x.name for x in source.glob(pattern))
            if not names:
                raise StoreError("Empty shipped asset group")
            pairs = [(_safe_path(source, name), _safe_path(target, name)) for name in sorted(names)]
        else:
            raise StoreError("Required bundled asset source is absent")
        for original, dest in pairs:
            if dest in destinations or not original.is_file() or original.is_symlink():
                raise StoreError("Invalid or duplicated shipped asset")
            destinations.add(dest)
            size = original.stat().st_size
            count += 1
            total += size
            if not 0 < size <= MAX_ASSET_BYTES or count > MAX_ASSETS or total > MAX_ASSET_TOTAL:
                raise StoreError("Example static asset budget exceeded")
            yield original, dest, size


def prepare_assets(root: Path, check: bool = False) -> dict[str, int]:
    """Copy only missing files, no generated regions/projects/cache. Read-only check optional."""
    root = root.resolve()
    counts = {"copied": 0, "matched": 0, "preserved": 0, "missing": 0}
    # Validate the full plan before making changes.
    entries = list(_entries(root))
    for original, dest, size in entries:
        if dest.exists() or dest.is_symlink():
            if dest.is_symlink() or not dest.is_file():
                raise StoreError("Unsafe existing static store asset")
            same = dest.stat().st_size == size and _sha(original) == _sha(dest)
            counts["matched" if same else "preserved"] += 1
            continue
        if check:
            counts["missing"] += 1
            continue
        dest.parent.mkdir(parents=True, exist_ok=True)
        fd, name = tempfile.mkstemp(prefix=".asset-", dir=dest.parent)
        temp = Path(name)
        try:
            with os.fdopen(fd, "wb") as out, original.open("rb") as source:
                shutil.copyfileobj(source, out, CHUNK)
                out.flush()
                os.fsync(out.fileno())
            if temp.stat().st_size != size or _sha(temp) != _sha(original):
                raise StoreError("Bundled asset changed during copy")
            if _publish(temp, dest):
                counts["copied"] += 1
            else:
                counts["preserved"] += 1
        finally:
            temp.unlink(missing_ok=True)
    return counts


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        # This is an immutable fixed HTTPS archive. No fallback to a different
        # download, latest alias, host, user-controlled URL or local target.
        raise StoreError("Geofabrik redirected the pinned archive; place the exact file manually")


def download_default(root: Path) -> bool:
    """Download only the pinned archive into the default example store, if missing."""
    dest = _safe_path(root.resolve(), f"examples/store/vector/{DEFAULT_NAME}")
    return download_default_to(dest)


def download_default_to(dest: Path) -> bool:
    """Shared host/container helper, accepting only the pinned filename in a trusted directory."""
    dest = Path(dest)
    if dest.name != DEFAULT_NAME or dest.parent.is_symlink():
        raise StoreError("Invalid default OSM destination")
    if dest.exists() or dest.is_symlink():
        if not dest.is_file() or dest.is_symlink():
            raise StoreError("Default PBF path is not a regular file")
        return False
    if not dest.parent.is_dir():
        raise StoreError("Example vector store is missing")
    if shutil.disk_usage(dest.parent).free < DEFAULT_BYTES + 64 * CHUNK:
        raise StoreError("Insufficient disk space for the dated PBF; free space or provide another source")
    opener = urllib.request.build_opener(_NoRedirect())
    request = urllib.request.Request(DEFAULT_URL, headers={"User-Agent": "RustMap-Studio example (https://github.com/uia-zyx/rust-map-studio)", "Accept-Encoding": "identity"})
    digest = hashlib.md5(usedforsecurity=False)  # publisher-provided integrity checksum over the immutable TLS archive
    count = 0
    deadline = time.monotonic() + 900
    fd, name = tempfile.mkstemp(prefix=".pbf-", suffix=".part", dir=dest.parent)
    temp = Path(name)
    try:
        with os.fdopen(fd, "wb") as out:
            try:
                with opener.open(request, timeout=30) as response:
                    if response.status != 200 or response.geturl() != DEFAULT_URL:
                        raise StoreError("Pinned Geofabrik archive unavailable")
                    declared = response.headers.get("Content-Length")
                    if declared is not None and declared != str(DEFAULT_BYTES):
                        raise StoreError("Unexpected dated PBF length")
                    while True:
                        if time.monotonic() > deadline:
                            raise StoreError("Dated PBF download timed out")
                        block = response.read(CHUNK)
                        if not block:
                            break
                        count += len(block)
                        if count > DEFAULT_BYTES:
                            raise StoreError("Dated PBF exceeds pinned byte count")
                        digest.update(block)
                        out.write(block)
            except (urllib.error.URLError, TimeoutError, OSError) as exc:
                raise StoreError("Cannot download the exact dated PBF; place it in examples/store/vector or set OSM_PBF") from exc
            if count != DEFAULT_BYTES or digest.hexdigest() != DEFAULT_MD5:
                raise StoreError("Dated PBF size/checksum verification failed; nothing published")
            out.flush()
            os.fsync(out.fileno())
        return _publish(temp, dest)
    finally:
        temp.unlink(missing_ok=True)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="compare shipped asset copies without modifying files")
    parser.add_argument("--download-osm", action="store_true", help="explicitly fetch the exact dated PBF if missing; never imports data")
    args = parser.parse_args(argv)
    if args.check and args.download_osm:
        parser.error("--check cannot download")
    root = Path(__file__).resolve().parents[1]
    try:
        stats = prepare_assets(root, check=args.check)
        print("Static example assets:", ", ".join(f"{key}={value}" for key, value in stats.items()))
        if args.download_osm:
            print("Exact dated PBF downloaded" if download_default(root) else "PBF already present; unchanged")
        return 1 if args.check and (stats['preserved'] or stats['missing']) else 0
    except (StoreError, OSError, ValueError, KeyError) as exc:
        print("Example store:", exc, file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
