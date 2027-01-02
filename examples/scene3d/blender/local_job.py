"""Experimental local RustMap GLB -> Blender job, without a public worker API."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

from render import inspect_glb

ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,127}\Z")
ENGINES = ("both", "cycles", "eevee")
DEVICES = ("cpu", "cuda", "optix", "hip", "oneapi", "metal")
BASE = Path(__file__).resolve().parent


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode("ascii")


def scene_request(port, project, z, x, y, layers=(), dem="auto"):
    if not 1 <= port <= 65535 or not 11 <= z <= 22 or not (0 <= x < (1 << z) and 0 <= y < (1 << z)):
        raise ValueError("Invalid local port or XYZ tile coordinates (Live3D: z11–22)")
    if project is not None and not ID.fullmatch(project):
        raise ValueError("Invalid project identifier")
    if any(not ID.fullmatch(layer) for layer in layers) or len(set(layers)) != len(layers):
        raise ValueError("Invalid or repeated layer identifier")
    if dem not in ("auto", "off") and not (dem.startswith("registry:") and ID.fullmatch(dem[9:])):
        raise ValueError("DEM must be auto, off or registry:<identifier>")
    query = {} if dem == "auto" else {"dem": dem}
    if layers:
        query["layers"] = ",".join(layers)
    prefix = f"/api/projects/{project}" if project is not None else ""
    url = f"http://127.0.0.1:{port}{prefix}/scene3d/{z}/{x}/{y}/model.glb?" + urllib.parse.urlencode(query)
    return url


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise urllib.error.HTTPError(req.full_url, code, "Redirect refused", headers, fp)


def fetch_scene(url, path, max_bytes, timeout):
    # URL is built internally from validated identifiers, never accepted from the CLI or HTTP.
    parsed = urllib.parse.urlsplit(url)
    if parsed.scheme != "http" or parsed.hostname != "127.0.0.1" or parsed.username or parsed.password:
        raise ValueError("Only the local RustMap server at 127.0.0.1 is allowed")
    match = re.fullmatch(r"/(?:api/projects/([A-Za-z0-9][A-Za-z0-9_.-]{0,127})/)?scene3d/(\d+)/(\d+)/(\d+)/model\.glb", parsed.path)
    if not match or parsed.fragment:
        raise ValueError("Only the RustMap scene GLB route is allowed")
    values = urllib.parse.parse_qs(parsed.query, strict_parsing=True)
    if any(key not in ("dem", "layers") or len(value) != 1 for key, value in values.items()):
        raise ValueError("Unexpected scene query selector")
    project, z, x, y = match.groups()
    scene_request(parsed.port or 80, project, int(z), int(x), int(y),
                  values["layers"][0].split(",") if "layers" in values else (),
                  values.get("dem", ["auto"])[0])
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    request = urllib.request.Request(url, headers={"Accept": "model/gltf-binary", "Accept-Encoding": "identity"})
    started = time.monotonic()
    count = 0
    with opener.open(request, timeout=timeout) as response:
        if response.status != 200 or response.headers.get_content_type() != "model/gltf-binary":
            raise ValueError("RustMap did not provide a GLB response")
        advertised = response.headers.get("Content-Length")
        if advertised is not None and not 0 < int(advertised) <= max_bytes:
            raise ValueError("GLB exceeds configured transfer capacity; no content truncated")
        if response.headers.get("Content-Encoding", "identity").lower() != "identity":
            raise ValueError("Compressed transfer encoding is not accepted")
        headers = {k.lower(): v for k, v in response.headers.items()
                   if k.lower().startswith("x-map-3d-") or k.lower() in ("etag", "content-type", "content-length", "x-map-request-id")}
        with path.open("xb") as output:
            while chunk := response.read(1024 * 1024):
                count += len(chunk)
                if count > max_bytes:
                    raise ValueError("GLB exceeds configured transfer capacity; no content truncated")
                if time.monotonic() - started > timeout:
                    raise TimeoutError("GLB transfer deadline exceeded")
                output.write(chunk)
    if advertised is not None and count != int(advertised):
        raise ValueError("Incomplete GLB transfer")
    doc = inspect_glb(path)
    generator = doc.get("asset", {}).get("generator", "")
    if not isinstance(generator, str) or not generator.startswith("RustMap Studio"):
        raise ValueError("Expected a GLB exported by RustMap Studio")
    return {"sha256": digest(path), "bytes": count, "headers": headers,
            "source_generator": generator, "source_extras": doc.get("extras", {})}


def runtime_identity():
    blender = shutil.which("blender")
    if not blender:
        raise RuntimeError("Blender executable unavailable; install Blender 4.3+")
    blender = Path(blender).resolve(strict=True)
    version = subprocess.run([str(blender), "--version"], capture_output=True, check=True, timeout=30).stdout.decode(errors="replace")
    return {"blender_version": version.splitlines()[0], "blender_binary_sha256": digest(blender),
            "blender_build_sha256": hashlib.sha256(version.encode()).hexdigest(),
            "scripts_sha256": {name: digest(BASE / name) for name in ("render.py", "render_glb.py", "local_job.py")},
            "host": {"system": platform.system(), "release": platform.release(), "machine": platform.machine(), "processor": platform.processor()}}


def expected_files(engine):
    engines = ("cycles", "eevee") if engine == "both" else (engine,)
    return ["scene.glb", "result/comparison.json"] + [f"result/{e}.png{suffix}" for e in engines for suffix in ("", ".json")]


def verify_job(path, identity, names):
    if path.is_symlink() or not path.is_dir() or (path / "manifest.json").is_symlink():
        raise ValueError("Unsafe job directory")
    manifest = json.loads((path / "manifest.json").read_text())
    if manifest.get("identity") != identity or manifest.get("status") != "rendered":
        raise ValueError("Cache manifest identity/status mismatch")
    files = manifest.get("files", {})
    if set(files) != set(names):
        raise ValueError("Cache manifest file set mismatch")
    for name in names:
        target = path / name
        relative_parents = [path.joinpath(*Path(name).parts[:i]) for i in range(1, len(Path(name).parts))]
        if target.is_symlink() or any(p.is_symlink() for p in relative_parents) or not target.is_file() or digest(target) != files[name]:
            raise ValueError("Cache artifact missing, changed or symlinked")
    return manifest


def run_job(a):
    if not 64 <= a.size <= 8192 or not 1 <= a.samples <= 4096 or a.threads < 1:
        raise ValueError("Size 64–8192, samples 1–4096 and positive thread count")
    if a.max_glb_mib < 1 or a.fetch_timeout < 1 or a.render_timeout < 1:
        raise ValueError("Capacity and deadlines must be positive")
    url = scene_request(a.port, a.project, a.z, a.x, a.y, a.layer, a.dem)
    runtime = runtime_identity()
    root = a.job_root.resolve()
    root.mkdir(parents=True, exist_ok=True, mode=0o700)
    names = expected_files(a.engine)
    with tempfile.TemporaryDirectory(prefix=".rustmap-job-", dir=root) as tmp:
        staging = Path(tmp) / "job"
        staging.mkdir(mode=0o700)
        source = staging / "scene.glb"
        provenance = fetch_scene(url, source, a.max_glb_mib * 1024 * 1024, a.fetch_timeout)
        settings = {"engine": a.engine, "cycles_device": a.cycles_device,
                    "cycles_denoise_requested": not a.no_denoise, "view": a.view,
                    "size": a.size, "samples": a.samples, "threads": a.threads}
        identity = {"schema": 1, "source_sha256": provenance["sha256"], "request": url,
                    "render": settings, "runtime": runtime}
        cache_identity = hashlib.sha256(canonical(identity)).hexdigest()
        # Graphics/compute driver and adapter identity cannot yet be attested. Never reuse these jobs.
        cacheable = a.engine == "cycles" and a.cycles_device == "cpu" and not a.fresh
        job_id = cache_identity if cacheable else f"{cache_identity}-{uuid.uuid4().hex}"
        final = root / job_id
        if final.exists() or final.is_symlink():
            verify_job(final, identity, names)
            return final, "cache-hit"
        command = [sys.executable, str(BASE / "render.py"), str(source), str(staging / "result"),
                   "--engine", a.engine, "--cycles-device", a.cycles_device,
                   "--size", str(a.size), "--samples", str(a.samples), "--threads", str(a.threads),
                   "--view", a.view, "--timeout", str(a.render_timeout)]
        if a.no_denoise:
            command.append("--no-denoise")
        # Only known local scripts/paths and validated enum settings. No shell or external instructions.
        with (staging / "render.log").open("wb") as log:
            proc = subprocess.run(command, cwd=staging, stdout=log, stderr=subprocess.STDOUT, check=False)
        if proc.returncode:
            # Surface useful diagnostics without publishing a successful cache entry.
            with (staging / "render.log").open("rb") as log:
                log.seek(max(0, log.seek(0, os.SEEK_END) - 8192))
                print(log.read().decode(errors="replace"), file=sys.stderr)
            raise RuntimeError("Blender job failed; no cache entry published")
        comparison = json.loads((staging / "result/comparison.json").read_text())
        engines = ("cycles", "eevee") if a.engine == "both" else (a.engine,)
        if comparison.get("source_sha256") != provenance["sha256"] or set(comparison.get("runs", {})) != set(engines) or any(comparison["runs"][e].get("status") != "rendered" for e in engines):
            raise ValueError("Renderer did not confirm every requested output")
        files = {name: digest(staging / name) for name in names}
        manifest = {"status": "rendered", "cache_identity": cache_identity, "cacheable": cacheable,
                    "identity": identity, "provenance": provenance, "files": files, "result": comparison}
        (staging / "manifest.json").write_bytes(canonical(manifest) + b"\n")
        verify_job(staging, identity, names)
        # Same-filesystem atomic publish; concurrent jobs may race, never overwrite prior results.
        try:
            staging.rename(final)
        except OSError:
            if not final.is_dir():
                raise
            verify_job(final, identity, names)
            return final, "cache-hit"
        return final, "rendered"


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("z", type=int)
    p.add_argument("x", type=int)
    p.add_argument("y", type=int)
    p.add_argument("--project", help="Project slug; omit for normal unscoped RustMap endpoint")
    p.add_argument("--port", type=int, default=8082)
    p.add_argument("--layer", action="append", default=[], help="Repeat for layer selection in display order")
    p.add_argument("--dem", default="auto", help="auto, off, registry:<id>")
    p.add_argument("--job-root", required=True, type=Path, help="Operator-selected private output directory; not taken from server")
    p.add_argument("--engine", choices=ENGINES, default="cycles")
    p.add_argument("--cycles-device", choices=DEVICES, default="cpu")
    p.add_argument("--size", type=int, default=512)
    p.add_argument("--samples", type=int, default=32)
    p.add_argument("--threads", type=int, default=min(4, os.cpu_count() or 1))
    p.add_argument("--view", choices=("nadir", "oblique"), default="nadir")
    p.add_argument("--no-denoise", action="store_true")
    p.add_argument("--fresh", action="store_true", help="Render again even if local CPU cache contains an identical scene")
    p.add_argument("--max-glb-mib", type=int, default=512, help="Transfer capacity; fail rather than trim objects")
    p.add_argument("--fetch-timeout", type=int, default=120)
    p.add_argument("--render-timeout", type=int, default=3600, help="Maximum time per engine, seconds")
    a = p.parse_args()
    try:
        job, status = run_job(a)
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
        p.exit(1, f"RustMap Blender job failed: {exc}\n")
    print(json.dumps({"status": status, "directory": str(job)}, ensure_ascii=False))


if __name__ == "__main__":
    main()
