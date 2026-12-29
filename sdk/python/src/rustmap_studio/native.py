"""Direct in-process RustMap rendering using the versioned C ABI.

The library must have been built/installed locally; no HTTP is involved.
"""
from __future__ import annotations

import ctypes as C
import ctypes.util
import json
import os
import threading
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

class NativeError(RuntimeError):
    """Native validation, device or rendering error."""

class _Buffer(C.Structure):
    _fields_ = [("id", C.c_uint64), ("len", C.c_size_t)]

def _library(path: str | os.PathLike[str] | None) -> C.CDLL:
    name = path or os.environ.get("RUSTMAP_LIBRARY") or ctypes.util.find_library("map_tile_render_gpu")
    if not name:
        raise NativeError("Set RUSTMAP_LIBRARY to the locally built RustMap shared library")
    try:
        lib = C.CDLL(os.fspath(name))
    except OSError as err:
        raise NativeError(f"Unable to load RustMap native library: {err}") from err
    lib.rustmap_v1_abi_version.argtypes = []
    lib.rustmap_v1_abi_version.restype = C.c_uint32
    if lib.rustmap_v1_abi_version() != 1:
        raise NativeError("Unsupported RustMap ABI (expected v1)")
    u32, u64, size, ptr = C.c_uint32, C.c_uint64, C.c_size_t, C.c_void_p
    signatures = {
        "renderer_create": [u32, C.POINTER(u64)],
        "renderer_destroy": [u64],
        "scene_load": [u64, ptr, size, C.POINTER(u64)],
        "scene_destroy": [u64, u64],
        "raster_load": [u64, ptr, size, C.POINTER(u64)],
        "postgis_load": [u64, ptr, size, ptr, size, C.POINTER(u64)],
        "render": [u64, u32, u32, u32, u32, ptr, size, C.POINTER(_Buffer)],
        "buffer_copy": [u64, u64, ptr, size],
        "buffer_destroy": [u64, u64],
    }
    for method, args in signatures.items():
        fn = getattr(lib, "rustmap_v1_" + method)
        fn.argtypes = args
        fn.restype = C.c_int32
    lib.rustmap_v1_last_error.argtypes = [ptr, size]
    lib.rustmap_v1_last_error.restype = size
    return lib

def _json(value: Any) -> bytes:
    if isinstance(value, str):
        return value.encode("utf-8")
    if isinstance(value, bytes):
        return value
    return json.dumps(value, ensure_ascii=False, allow_nan=False, separators=(",", ":")).encode("utf-8")

class NativeRenderer:
    """Owns reusable local vector scenes and an explicit CPU/WGPU/CUDA backend.

    Render layer dictionaries from bottom to top using integer handles returned
    by load_geojson(). Use a context manager or close() to release everything.
    """
    def __init__(self, backend: str = "cpu", library: str | os.PathLike[str] | None = None):
        self._lib = _library(library)
        self._lock = threading.RLock()
        self._id = 0
        try:
            code = {"cpu": 0, "wgpu": 1, "cuda": 2}[backend]
        except KeyError:
            raise ValueError(f"unknown backend: {backend}") from None
        out = C.c_uint64()
        self._call("renderer_create", code, C.byref(out))
        self._id = out.value

    def _call(self, method: str, *args: Any) -> None:
        code = getattr(self._lib, "rustmap_v1_" + method)(*args)
        if code:
            n = self._lib.rustmap_v1_last_error(None, 0)
            msg = C.create_string_buffer(n)
            self._lib.rustmap_v1_last_error(msg, n)
            raise NativeError(msg.value.decode("utf-8", "replace"))

    def _open(self) -> int:
        if not self._id:
            raise NativeError("renderer is closed")
        return self._id

    def load_geojson(self, data: Mapping[str, Any] | str | bytes) -> int:
        payload = _json(data)
        out = C.c_uint64()
        with self._lock:
            self._call("scene_load", self._open(), C.c_char_p(payload), len(payload), C.byref(out))
        return out.value

    def load_file(self, path: str | os.PathLike[str]) -> int:
        # Enforce the engine limit before allocating an arbitrary file.
        with Path(path).open("rb") as stream:
            payload = stream.read(32 * 1024 * 1024 + 1)
        if len(payload) > 32 * 1024 * 1024:
            raise NativeError("SDK GeoJSON exceeds 32 MiB")
        return self.load_geojson(payload)

    def load_raster_file(self, path: str | os.PathLike[str]) -> int:
        """Load a native RGB(A) local raster; requires sdk-gdal and libGDAL."""
        payload = os.fspath(path).encode("utf-8")
        out = C.c_uint64()
        with self._lock:
            self._call("raster_load", self._open(), C.c_char_p(payload), len(payload), C.byref(out))
        return out.value

    def load_postgis(self, dsn: str, spec: Mapping[str, Any]) -> int:
        """Load a bounded, typed, immutable PostGIS snapshot without HTTP."""
        credentials = dsn.encode("utf-8")
        payload = _json(spec)
        out = C.c_uint64()
        with self._lock:
            self._call("postgis_load", self._open(), C.c_char_p(credentials), len(credentials),
                       C.c_char_p(payload), len(payload), C.byref(out))
        return out.value

    def unload(self, scene: int) -> None:
        with self._lock:
            self._call("scene_destroy", self._open(), scene)

    def render(self, z: int, x: int, y: int, layers: Sequence[Mapping[str, Any]], *, format: str = "png") -> bytes:
        if not all(isinstance(v, int) and not isinstance(v, bool) and 0 <= v <= 0xFFFFFFFF for v in (z, x, y)):
            raise ValueError("XYZ must be unsigned 32-bit integers")
        if format not in ("png", "rgba"):
            raise ValueError("format must be png or rgba")
        payload = _json(layers)
        out = _Buffer()
        with self._lock:
            renderer = self._open()
            self._call("render", renderer, z, x, y, int(format == "rgba"), C.c_char_p(payload), len(payload), C.byref(out))
            try:
                data = C.create_string_buffer(out.len)
                self._call("buffer_copy", renderer, out.id, data, out.len)
                return data.raw
            finally:
                self._call("buffer_destroy", renderer, out.id)

    def render_png(self, z: int, x: int, y: int, layers: Sequence[Mapping[str, Any]]) -> bytes:
        return self.render(z, x, y, layers)

    def render_rgba(self, z: int, x: int, y: int, layers: Sequence[Mapping[str, Any]]) -> bytes:
        return self.render(z, x, y, layers, format="rgba")

    def close(self) -> None:
        with self._lock:
            if self._id:
                self._call("renderer_destroy", self._id)
                self._id = 0

    def __enter__(self) -> NativeRenderer:
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()
