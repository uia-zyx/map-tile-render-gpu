#!/usr/bin/env python3
"""Optional, local Panorama MAPAPI civil sheet exporter. Never called by HTTP."""
import argparse
import ctypes
import hashlib
import importlib
import json
import math
import os
from pathlib import Path
import re
import signal
import struct
import subprocess
import sys
import tempfile
import zlib

MAX_PNG = 256 * 1024**2
PNG = b"\x89PNG\r\n\x1a\n"


class ExportError(Exception):
    pass


def regular(root, name, suffixes, limit):
    if not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,127}", name) or Path(name).suffix.lower() not in suffixes:
        raise ExportError("Invalid input alias or format")
    p = root / name
    if p.is_symlink() or not p.is_file() or p.resolve().parent != root or p.stat().st_size > limit:
        raise ExportError("Missing or out-of-budget trusted input")
    return p


def layout(outer, inner, scale, dpi):
    if not all(math.isfinite(x) for x in (*outer, *inner)):
        raise ExportError("Invalid projected frame")
    x1, y1, x2, y2 = outer
    a, b, c, d = inner
    if not (x1 <= a < c <= x2 and y1 <= b < d <= y2 and (x1 < a or y1 < b or x2 > c or y2 > d)):
        raise ExportError("Marginal frame absent or outside document")
    width, height = (y2-y1) * 1000 / scale, (x2-x1) * 1000 / scale
    w, h = round(width*dpi/25.4), round(height*dpi/25.4)
    if not (1 <= w <= 10000 and 1 <= h <= 10000 and w*h <= 100_000_000):
        raise ExportError("Sheet exceeds 10000-pixel bounds; reduce DPI")
    return w, h, width, height


def frame_tuple(f):
    return tuple(float(getattr(f, k)) for k in ("X1", "Y1", "X2", "Y2"))


def chunk(kind, payload):
    return struct.pack(">I", len(payload)) + kind + payload + struct.pack(">I", zlib.crc32(kind + payload))


def set_png_density(path, width, height, dpi):
    """Validate chunk structure/CRC and set physical density without pixel changes."""
    if path.is_symlink() or not path.is_file() or not 0 < path.stat().st_size <= MAX_PNG:
        raise ExportError("SDK PNG missing or oversized")
    data = path.read_bytes()
    if data[:8] != PNG:
        raise ExportError("SDK did not return PNG")
    pos, out, seen_idat, seen_end = 8, bytearray(PNG), False, False
    while pos + 12 <= len(data):
        n = struct.unpack_from(">I", data, pos)[0]
        end = pos+12+n
        if end > len(data):
            raise ExportError("Truncated PNG")
        typ, payload = data[pos+4:pos+8], data[pos+8:end-4]
        if zlib.crc32(typ + payload) != struct.unpack_from(">I", data, end-4)[0]:
            raise ExportError("Invalid PNG checksum")
        if pos == 8:
            if typ != b"IHDR" or n != 13 or struct.unpack_from(">II", payload) != (width,height):
                raise ExportError("SDK PNG dimensions do not match print scale")
            ppm = round(dpi / 0.0254)
            out += data[pos:end] + chunk(b"pHYs", struct.pack(">IIB", ppm, ppm, 1))
        elif typ != b"pHYs":
            out += data[pos:end]
        seen_idat |= typ == b"IDAT"
        if typ == b"IEND":
            seen_end = n == 0 and end == len(data)
            break
        pos = end
    if not (seen_idat and seen_end):
        raise ExportError("Incomplete PNG")
    path.write_bytes(out)


def sdk_paths():
    try:
        directory = Path(os.environ["PANORAMA_SDK_PYTHON_DIR"]).resolve(strict=True)
        library = Path(os.environ["PANORAMA_GIS_ACCESS_LIBRARY"]).resolve(strict=True)
    except (KeyError, OSError):
        raise ExportError("Licensed Panorama SDK Python directory/access library not configured") from None
    if not directory.is_dir() or not library.is_file():
        raise ExportError("Configured SDK runtime unavailable")
    return directory, library


def load_sdk():
    directory, library = sdk_paths()
    os.environ["gisaccesdll"] = str(library)
    sys.path.insert(0, str(directory))
    return tuple(importlib.import_module(n) for n in ("mapapi", "sitapi", "maptype", "mapsyst"))


def render_native(paths, destination, scale, dpi, modules):
    api, sit, typ, syst = modules
    def constant(name):
        for mod in (typ, syst, api, sit):
            if hasattr(mod, name):
                return getattr(mod, name)
        raise ExportError("Installed SDK wrapper lacks " + name)
    # Use vendor bindings and structures, never a handwritten native ABI.
    api.mapMessageEnable(0)
    api.mapUseInsideThread(2)
    hmap = None
    try:
        err = ctypes.c_long()
        hmap = api.mapOpenAnyDataPro(syst.WTEXT(str(paths[0])), constant("GENERIC_READ"),
                                   ctypes.byref(err), syst.WTEXT(""), 0)
        if not hmap:
            raise ExportError("Native map open failed (check SDK license/runtime/source)")
        if not sit.mapGetPrintFlag(hmap, hmap) or sit.mapGetSiteHidePassportFlag(hmap, hmap):
            raise ExportError("Source does not permit printing or passport inspection")
        if sit.mapGetSiteListCount(hmap, hmap) != 1:
            raise ExportError("Exactly one prepared native civilian sheet is required")
        if sit.mapGetSiteScale(hmap, hmap) != scale:
            raise ExportError("Requested scale differs from native sheet passport")
        inner = typ.DFRAME()
        if not sit.mapGetSiteListFrame(hmap, hmap, 1, ctypes.byref(inner)):
            raise ExportError("Native sheet frame unavailable")
        overlay = api.mapCreateAndAppendTempSitePro(hmap, syst.WTEXT(str(paths[1])), 1)
        if not overlay or not sit.mapSetSiteScale(hmap, overlay, scale):
            raise ExportError("Temporary decoration site unavailable")
        center = typ.DOUBLEPOINT()
        if not sit.mapAddMarginalRepresentationSiteUn(hmap, overlay, syst.WTEXT(str(paths[2])),
                                                       ctypes.byref(inner), 0.0, ctypes.byref(center)):
            raise ExportError("Native classifier/frame template decoration failed")
        outer = typ.DFRAME()
        if not api.mapGetTotalBorder(hmap, ctypes.byref(outer), constant("PP_PLANE")):
            raise ExportError("Native decorated document bounds unavailable")
        w, h, mm_w, mm_h = layout(frame_tuple(outer), frame_tuple(inner), scale, dpi)
        if not api.mapPaintByFrameToFilePro(hmap, syst.WTEXT(str(destination)), 1,
                                             ctypes.byref(outer), w, h, 0, None, None):
            raise ExportError("Native PNG render failed")
        set_png_density(destination, w, h, dpi)
        return {"scale_denominator": scale, "dpi": dpi, "pixels": [w,h],
                "projected_mm": [mm_w,mm_h], "inner_ne_m": frame_tuple(inner),
                "outer_ne_m": frame_tuple(outer)}
    finally:
        if hmap:
            api.mapCloseData(hmap)
        api.mapCloseMapAccess()


def digest(p):
    with p.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def validate(a):
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", a.job or ""):
        raise ExportError("Invalid job alias")
    if not 1000 <= a.scale <= 1_000_000 or not 72 <= a.dpi <= 600 or not 15 <= a.timeout <= 600:
        raise ExportError("Scale, DPI or timeout out of bounds")
    if not a.civilian:
        raise ExportError("Explicit civilian, licensed input confirmation required")
    root = Path(a.store).resolve(strict=True)
    src, dst = root/"inputs", root/"outputs"
    if src.is_symlink() or dst.is_symlink() or not src.is_dir() or not dst.is_dir():
        raise ExportError("Create separate local inputs and outputs directories")
    return (regular(src, a.map, {".sitx"}, 1024**3),
            regular(src, a.classifier, {".rsc", ".rscz"}, 32*1024**2),
            regular(src, a.frame, {".frm"}, 32*1024**2)), dst


def worker(a):
    import resource
    resource.setrlimit(resource.RLIMIT_FSIZE, (MAX_PNG, MAX_PNG))
    paths, dst = validate(a)
    staged = Path(a.worker).resolve(strict=True)
    if staged.parent != dst or not staged.name.startswith(".panorama-") or staged.is_symlink():
        raise ExportError("Invalid private staging directory")
    before = [digest(p) for p in paths]
    info = render_native(paths, staged/"sheet.png", a.scale, a.dpi, load_sdk())
    if before != [digest(p) for p in paths]:
        raise ExportError("Source input changed during native render")
    manifest = dict(info, backend="panorama-mapapi", source_sha256=before[0],
                    classifier_sha256=before[1], frame_sha256=before[2],
                    output_sha256=digest(staged/"sheet.png"))
    (staged/"manifest.json").write_text(json.dumps(manifest, indent=2)+"\n", encoding="utf-8")


def export(a):
    if sys.platform != "linux":
        raise ExportError("This bridge supports Linux licensed SDK runtime only")
    _, dst = validate(a)
    sdk_paths()
    final = dst/a.job
    # Reserve the result directory atomically; never overwrite existing jobs.
    final.mkdir(mode=0o700)
    try:
        with tempfile.TemporaryDirectory(prefix=".panorama-", dir=dst) as tmp:
            args = [sys.executable, "-I", str(Path(__file__).resolve()), "--store", str(Path(a.store).resolve()),
                    "--map", a.map, "--classifier", a.classifier, "--frame", a.frame, "--job", a.job,
                    "--scale", str(a.scale), "--dpi", str(a.dpi), "--timeout", str(a.timeout),
                    "--civilian", "--worker", tmp]
            proc = subprocess.Popen(args, start_new_session=True, stdout=subprocess.DEVNULL,
                                    stderr=subprocess.DEVNULL)
            try:
                proc.wait(timeout=a.timeout)
            except subprocess.TimeoutExpired:
                raise ExportError("Native SDK export timed out") from None
            finally:
                if proc.poll() is None:
                    try:
                        os.killpg(proc.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    proc.wait()
            staged = Path(tmp)
            if proc.returncode != 0:
                error = staged/"error.json"
                message = "Native SDK failed; check licensed runtime and input classifier/template"
                if error.is_file() and not error.is_symlink() and error.stat().st_size < 4096:
                    try:
                        result = json.loads(error.read_text())
                        if isinstance(result, dict) and isinstance(result.get("error"), str):
                            message = result["error"]
                    except (ValueError, OSError):
                        pass
                raise ExportError(message)
            for name in ("sheet.png", "manifest.json"):
                p = staged/name
                if p.is_symlink() or not p.is_file():
                    raise ExportError("SDK output absent")
                p.rename(final/name)
        return final
    except BaseException:
        for name in ("sheet.png", "manifest.json"):
            (final/name).unlink(missing_ok=True)
        final.rmdir()
        raise


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--store", default="examples/store/panorama")
    p.add_argument("--map")
    p.add_argument("--classifier")
    p.add_argument("--frame")
    p.add_argument("--job")
    p.add_argument("--scale", type=int, default=50000)
    p.add_argument("--dpi", type=int, default=300)
    p.add_argument("--timeout", type=int, default=180)
    p.add_argument("--civilian", action="store_true")
    p.add_argument("--check", action="store_true")
    p.add_argument("--worker", help=argparse.SUPPRESS)
    a = p.parse_args()
    try:
        if a.check:
            sdk_paths()
            print(json.dumps({"runtime_paths_configured": True, "license_verified": False}))
        elif a.worker:
            worker(a)
        else:
            print(export(a))
        return 0
    except (ExportError, OSError, TypeError, ValueError, AttributeError, ImportError) as e:
        msg = str(e) if isinstance(e, ExportError) else "SDK/runtime or local filesystem unavailable"
        if a.worker and isinstance(e, ExportError):
            # Private staging created by trusted launcher; no arbitrary error output paths.
            try:
                _, dst = validate(a)
                stage = Path(a.worker).resolve(strict=True)
                if stage.parent == dst and stage.name.startswith(".panorama-"):
                    (stage/"error.json").write_text(json.dumps({"error": msg}))
            except (ExportError, OSError, ValueError):
                pass
        print(msg, file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
