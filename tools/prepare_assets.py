#!/usr/bin/env python3
"""Explicit, idempotent preparation of project-owned style sources and original local fonts.

The ordinary renderer never calls this program. Only the publisher's exact
reviewed TopoFonts archive is accepted; the Windows installer is data only.
"""
from __future__ import annotations

import argparse
import errno
import hashlib
import io
import json
import os
import re
import stat
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FONT_URL = "https://gisinfo.ru/download/?id=97"
FONT_CDN = "https://gistoolkit.com/download/fonts.zip"
PUBLISHER_PAGE = "https://gisinfo.ru/products/rulfonts.htm"
ARCHIVE_SHA256 = "bfb8523efcd469e0b1a87a648f2417ef13d4d77a3399522e40d35b924eb052cb"
ARCHIVE_MAX = 2 * 1024 * 1024
FONT_MAX = 4 * 1024 * 1024
FILES = {
    "Bm431.ttf": "39263deac2728a26783581da0e6694c252df6fbd18c09085bc8f9c9434f87355",
    "Ch122.ttf": "44daf50dafc7a4598a0a083d4f99ee68c15ede3307a117061cec4164d6af06ec",
    "D231.ttf": "88704c6b4f14d54e3af42cb19dd53803d09d6b70617cb5c6897057849a387208",
    "D431.ttf": "941a0d6c8ce53ea5477b07a655e67f10519f313186a84f6296e5cb83962eb428",
    "D432.ttf": "b51501d7354f62197082c4e227fcb6eda552814b732c5648ce2fe18d5343221c",
    "Do431.ttf": "88e8c81780c7d5812eb7a47c873348c32e8d2abe4648171c5adb1258d610cce9",
    "P131.ttf": "c05feae45f64263187c088996c2f38de30c08b1371e644a615722e8aa4e532db",
    "P152.ttf": "fedbeaedbdeeaf91e1c5c04d2471f300c029be328361b3a17002b4b58b4ca292",
    "T132.ttf": "0914db33fff9c244b6ce5c4311cf50b9d797e85d4cccab15ad5b941580ce8461",
}
PRESET_FILES = ("README.md", "russian-topo.json", "osm-overview.json", "usgs-civil.json",
                "european-topo.json", "historical-civil-catalog.json")
SETUP_ENTRY = "TopoFonts 1.1.9/Setup.exe"
README_ENTRY = "TopoFonts 1.1.9/readme.txt"
README_SHA256 = "0acdd083ea6a70e43928b325a85652e5305a774cf95ff484097b865e0ec68423"


class AssetError(RuntimeError):
    pass


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def safe_dir(path: Path) -> Path:
    """Never install into a symlink/non-directory or follow a replaced path."""
    if path == path.parent:
        return path
    safe_dir(path.parent)
    try:
        meta = path.lstat()
    except FileNotFoundError:
        try:
            path.mkdir(mode=0o755)
        except FileExistsError:
            pass
        meta = path.lstat()
    if not stat.S_ISDIR(meta.st_mode) or stat.S_ISLNK(meta.st_mode):
        raise AssetError(f"Not a plain directory: {path}")
    return path


def read_plain(path: Path, limit: int) -> bytes:
    meta = path.lstat()
    if not stat.S_ISREG(meta.st_mode) or meta.st_size > limit:
        raise AssetError(f"Not a bounded regular file: {path}")
    fd = os.open(path, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_BINARY", 0))
    with os.fdopen(fd, "rb") as f:
        opened = os.fstat(f.fileno())
        if not stat.S_ISREG(opened.st_mode) or (meta.st_dev, meta.st_ino) != (opened.st_dev, opened.st_ino):
            raise AssetError(f"File changed during verification: {path}")
        data = f.read(limit + 1)
    if len(data) > limit:
        raise AssetError(f"File exceeds bounded size: {path}")
    return data


def status(path: Path, expected: str, limit: int) -> str:
    try:
        return "identical" if digest(read_plain(path, limit)) == expected else "conflict"
    except FileNotFoundError:
        return "missing"
    except (AssetError, OSError):
        return "conflict"


def install_new(path: Path, data: bytes, limit: int) -> str:
    """Atomic hard-link no-clobber where available, exclusive write fallback.

    Never removes or overwrites pre-existing user files, including symlinks.
    Temp data is created only in the destination directory and cleaned up.
    """
    safe_dir(path.parent)
    expected = digest(data)
    state = status(path, expected, limit)
    if state != "missing":
        return state
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(prefix=".rustmap-assets-", dir=path.parent, delete=False) as tmp:
            temporary = Path(tmp.name)
            tmp.write(data)
            tmp.flush()
            os.fsync(tmp.fileno())
        temporary.chmod(0o644)
        try:
            os.link(temporary, path)
            return "installed"
        except FileExistsError:
            state = status(path, expected, limit)
            if state == "missing":
                raise AssetError("Destination changed during installation; retry the helper")
            return state
        except OSError as e:
            if e.errno not in (errno.EXDEV, errno.ENOSYS, errno.EPERM, errno.EACCES,
                               getattr(errno, "EOPNOTSUPP", 95), getattr(errno, "ENOTSUP", 95)):
                raise
            # Some Windows bind-mount filesystems do not support hard links.
            # O_EXCL is also race-safe and cannot truncate an existing path.
            try:
                fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL |
                             getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_BINARY", 0), 0o644)
            except FileExistsError:
                state = status(path, expected, limit)
                if state == "missing":
                    raise AssetError("Destination changed during installation; retry the helper")
                return state
            own = os.fstat(fd)
            try:
                with os.fdopen(fd, "wb") as f:
                    f.write(data)
                    f.flush()
                    os.fsync(f.fileno())
            except OSError:
                # Remove only a partial file created by our exclusive open.
                try:
                    current = path.lstat()
                    if stat.S_ISREG(current.st_mode) and (current.st_dev, current.st_ino) == (own.st_dev, own.st_ino):
                        path.unlink()
                except FileNotFoundError:
                    pass
                raise
            return "installed"
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


class PublisherRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if newurl not in (FONT_URL, FONT_CDN):
            raise AssetError("Unexpected publisher redirect; no alternate source allowed")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def download_archive() -> bytes:
    opener = urllib.request.build_opener(PublisherRedirect())
    request = urllib.request.Request(FONT_URL, headers={"User-Agent": "RustMapStudio/asset-preparation", "Accept": "application/zip,*/*"})
    try:
        with opener.open(request, timeout=25) as response:
            if response.geturl() not in (FONT_URL, FONT_CDN):
                raise AssetError("Unexpected final publisher URL")
            deadline = time.monotonic() + 60
            data = bytearray()
            while len(data) <= ARCHIVE_MAX:
                if time.monotonic() > deadline:
                    raise AssetError("Publisher download timed out")
                chunk = response.read(min(65536, ARCHIVE_MAX + 1 - len(data)))
                if not chunk:
                    break
                data.extend(chunk)
            if len(data) > ARCHIVE_MAX:
                raise AssetError("Publisher archive exceeds reviewed size limit")
            return bytes(data)
    except (urllib.error.URLError, TimeoutError, OSError) as exc:
        raise AssetError("Official archive unavailable. No mirror/fallback used; retry or provide the official ZIP with --archive.") from exc


def verified_archive(data: bytes) -> tuple[bytes, bytes]:
    if len(data) > ARCHIVE_MAX or digest(data) != ARCHIVE_SHA256:
        raise AssetError("Official TopoFonts 1.1.9 archive SHA-256 mismatch; nothing from that archive was installed")
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        expected = {"TopoFonts 1.1.9/", SETUP_ENTRY, README_ENTRY}
        if set(archive.namelist()) != expected or len(archive.infolist()) != len(expected):
            raise AssetError("Unexpected official archive layout")
        if archive.getinfo(SETUP_ENTRY).file_size > 4 * 1024 * 1024 or archive.getinfo(README_ENTRY).file_size > 32 * 1024:
            raise AssetError("Unexpected archive member bounds")
        readme = archive.read(README_ENTRY)
        if digest(readme) != README_SHA256:
            raise AssetError("Original publisher readme SHA-256 mismatch")
        return archive.read(SETUP_ENTRY), readme


def static_extract(data: bytes, extractor: str = "innoextract") -> tuple[dict[str, bytes], bytes]:
    setup, readme = verified_archive(data)
    with tempfile.TemporaryDirectory(prefix="rustmap-topofonts-") as temp:
        path = Path(temp)
        installer = path / "Setup.exe"
        installer.write_bytes(setup)
        destination = path / "extracted"
        destination.mkdir()
        # Never execute Setup.exe, even if the static extractor is absent.
        cmd = [extractor, "--extract", "--output-dir", str(destination)]
        for name in FILES:
            cmd += ["--include", name]
        cmd += [str(installer)]
        try:
            subprocess.run(cmd, check=True, timeout=60, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                           cwd=path, stdin=subprocess.DEVNULL)
        except (OSError, subprocess.SubprocessError) as exc:
            raise AssetError("Static font extraction failed; use innoextract 1.9, never the Windows installer") from exc
        expected_paths = {destination / "fonts" / name for name in FILES}
        actual_paths = {p for p in destination.rglob("*") if not p.is_dir() or p.is_symlink()}
        if actual_paths != expected_paths or (destination / "fonts").is_symlink():
            raise AssetError("Unexpected static extraction output")
        result = {name: read_plain(destination / "fonts" / name, FONT_MAX) for name in FILES}
        if any(digest(result[name]) != expected for name, expected in FILES.items()):
            raise AssetError("Extracted font SHA-256 mismatch; nothing from that archive was installed")
        return result, readme


def original_catalog(presets: Path) -> dict[Path, bytes]:
    result = {Path(name): read_plain(presets / name, 1024 * 1024) for name in PRESET_FILES}
    manifest_bytes = read_plain(presets / "symbols/manifest.json", 1024 * 1024)
    manifest = json.loads(manifest_bytes)
    items = manifest.get("items")
    if not isinstance(items, list) or not 1 <= len(items) <= 96:
        raise AssetError("Invalid bundled symbol manifest")
    seen = set()
    result[Path("symbols/manifest.json")] = manifest_bytes
    for item in items:
        name = item.get("file") if isinstance(item, dict) else None
        if not isinstance(name, str) or not re.fullmatch(r"[a-z0-9-]+\.svg", name) or name in seen:
            raise AssetError("Invalid or duplicated bundled symbol filename")
        seen.add(name)
        result[Path("symbols") / name] = read_plain(presets / "symbols" / name, 256 * 1024)
    return result


def attribution_text() -> bytes:
    return ("TopoFonts 1.1.9 / 5.1 – original nine map typefaces, 19.08.2026\n"
            "© Panorama Group. Publisher attribution: " + PUBLISHER_PAGE + "\n"
            "Official download: " + FONT_URL + "\n"
            "Official archive SHA-256: " + ARCHIVE_SHA256 + "\n"
            "Publisher states unrestricted use with a link to its page; no explicit public redistribution grant was found.\n"
            "Use local legally acquired files. The original TTFs are unmodified. Setup.exe was not executed.\n").encode("utf-8")


def prepare(stores: list[Path], presets: Path, fonts: bool, archive: Path | None,
            extractor: str = "innoextract") -> int:
    """Prepare selected stores, returning 2 on preserved conflicting files."""
    totals = {"installed": 0, "identical": 0, "conflict": 0}

    def put(path: Path, data: bytes, limit: int):
        state = install_new(path, data, limit)
        totals[state] += 1
        if state == "conflict":
            print("PRESERVED (different or unsafe existing path):", path, file=sys.stderr)

    catalog = original_catalog(presets)
    font_dirs = []
    for store in stores:
        style = safe_dir(store / "style")
        # One editable source library, outside the mutable runtime PNG/symbol
        # quota and project-specific pattern namespaces. Geographic PBF/DEM
        # data and active projects are deliberately not copied or touched.
        library = safe_dir(style / "builtin-library")
        for relative, data in catalog.items():
            put(library / relative, data, 1024 * 1024)
        if fonts:
            font_dirs.append(safe_dir(style / "fonts" / "historical"))
        print(f"Built-in source library: {library} ({len(catalog)} files)")
    if fonts:
        missing = any(status(folder / name, expected, FONT_MAX) == "missing"
                      for folder in font_dirs for name, expected in FILES.items())
        data = readme = None
        if missing:
            raw = read_plain(archive, ARCHIVE_MAX) if archive is not None else download_archive()
            data, readme = static_extract(raw, extractor)
        for folder in font_dirs:
            for name, expected in FILES.items():
                if data is not None:
                    put(folder / name, data[name], FONT_MAX)
                else:
                    state = status(folder / name, expected, FONT_MAX)
                    if state == "missing":
                        raise AssetError("Font disappeared while preparing; run helper again")
                    totals[state] += 1
                    if state == "conflict":
                        print("PRESERVED (different or unsafe existing path):", folder / name, file=sys.stderr)
            put(folder / "ATTRIBUTION.txt", attribution_text(), 64 * 1024)
            put(folder / "SHA256SUMS", "".join(f"{checksum}  {name}\n" for name, checksum in FILES.items()).encode(), 64 * 1024)
            if readme is not None:
                put(folder / "README-original.txt", readme, 64 * 1024)
            else:
                readme_state = status(folder / "README-original.txt", README_SHA256, 64 * 1024)
                if readme_state != "missing":
                    totals[readme_state] += 1
                    if readme_state == "conflict":
                        print("PRESERVED (different or unsafe existing path):", folder / "README-original.txt", file=sys.stderr)
            verified = sum(status(folder / name, expected, FONT_MAX) == "identical" for name, expected in FILES.items())
            print(f"Verified original fonts: {verified}/{len(FILES)} in {folder}")
    print("Asset preparation:", ", ".join(f"{key}={value}" for key, value in totals.items()))
    return 2 if totals["conflict"] else 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scope", choices=("root", "examples", "both"), default="examples")
    parser.add_argument("--store", type=Path, help="explicit operator-selected local store directory (native CLI)")
    parser.add_argument("--archive", type=Path, help="local ORIGINAL publisher ZIP, instead of downloading it")
    parser.add_argument("--without-fonts", action="store_true", help="prepare only existing project-owned assets; never use network")
    parser.add_argument("--innoextract", default="innoextract", help="trusted locally installed static extractor command")
    args = parser.parse_args(argv)
    if args.without_fonts and args.archive:
        parser.error("--archive cannot be used with --without-fonts")
    if args.store and args.scope != "examples":
        parser.error("--store selects one explicit store; do not combine with --scope")
    stores = [args.store.absolute()] if args.store else [ROOT / ("store" if scope == "root" else "examples/store")
              for scope in ("root", "examples") if args.scope in (scope, "both")]
    try:
        return prepare(stores, ROOT / "examples/presets", not args.without_fonts, args.archive, args.innoextract)
    except (AssetError, OSError, ValueError, zipfile.BadZipFile) as exc:
        print("Asset preparation failed:", exc, file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
