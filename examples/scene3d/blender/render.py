"""Offline A/B render of an exported RustMap Studio Live3D tile."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys


def inspect_glb(path):
    with path.open("rb") as f:
        header = f.read(20)
        if len(header) != 20:
            raise ValueError("Truncated GLB header")
        magic, version, total, json_size, chunk = struct.unpack("<4sIII4s", header)
        if magic != b"glTF" or version != 2 or total != path.stat().st_size or chunk != b"JSON":
            raise ValueError("Expected a complete GLB 2.0 file")
        if json_size > min(32 * 1024 * 1024, total - 20):
            raise ValueError("Invalid or oversized GLB metadata")
        doc = json.loads(f.read(json_size))
    if not doc.get("meshes"):
        raise ValueError("GLB contains no mesh")
    # Refuse external resources, including URI-bearing extensions. Blender never needs the network.
    todo = [doc]
    while todo:
        value = todo.pop()
        if isinstance(value, dict):
            if any(k.lower() == "uri" for k in value):
                raise ValueError("External/URI resources are not accepted; export a self-contained GLB")
            todo.extend(value.values())
        elif isinstance(value, list):
            todo.extend(value)
    return doc


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("source", type=Path)
    p.add_argument("output", type=Path, help="New output directory; existing results are not overwritten")
    p.add_argument("--engine", choices=("both", "cycles", "eevee"), default="both")
    p.add_argument("--cycles-device", choices=("cpu", "cuda", "optix", "hip", "oneapi", "metal"), default="cpu")
    p.add_argument("--size", type=int, default=512)
    p.add_argument("--samples", type=int, default=32)
    p.add_argument("--threads", type=int, default=min(4, os.cpu_count() or 1))
    p.add_argument("--view", choices=("nadir", "oblique"), default="nadir")
    p.add_argument("--no-denoise", action="store_true")
    p.add_argument("--timeout", type=int, help="Optional maximum seconds for each Blender subprocess")
    a = p.parse_args()
    if not 64 <= a.size <= 8192 or not 1 <= a.samples <= 4096 or a.threads < 1 or (a.timeout is not None and a.timeout < 1):
        p.error("size 64–8192, samples 1–4096, positive thread count and timeout")
    source = a.source.resolve(strict=True)
    document = inspect_glb(source)
    blender = shutil.which("blender")
    if not blender:
        p.error("Blender executable unavailable; install Blender 4.3+ from blender.org")
    output = a.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    script = Path(__file__).with_name("render_glb.py").resolve()
    with source.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    result = {"source_sha256": digest, "source_generator": document.get("asset", {}).get("generator"),
              "source_extras": document.get("extras", {}), "runs": {}}
    engines = ("cycles", "eevee") if a.engine == "both" else (a.engine,)
    for engine in engines:
        target = output / f"{engine}.png"
        command = [blender, "--background", "--factory-startup", "--disable-autoexec", "--python-exit-code", "1",
                   "--threads", str(a.threads), "--python", str(script), "--", "--source", str(source), "--output", str(target),
                   "--engine", engine, "--device", a.cycles_device if engine == "cycles" else "auto",
                   "--size", str(a.size), "--samples", str(a.samples), "--view", a.view]
        if a.no_denoise:
            command.append("--no-denoise")
        try:
            proc = subprocess.run(command, cwd=output, check=False, timeout=a.timeout, env={**os.environ,
                                  "BLENDER_USER_CONFIG": str(output / "blender-config"),
                                  "XDG_CONFIG_HOME": str(output / "config"),
                                  "XDG_CACHE_HOME": str(output / "cache")})
        except subprocess.TimeoutExpired:
            print(f"{engine}: render_timeout after {a.timeout} seconds", file=sys.stderr)
            result["runs"][engine] = {"status": "failed", "reason": "render_timeout"}
            (output / "comparison.json").write_text(json.dumps(result, indent=2) + "\n")
            continue
        meta = Path(str(target) + ".json")
        if proc.returncode or not target.is_file() or not meta.is_file():
            result["runs"][engine] = {"status": "failed", "exit_code": proc.returncode}
        else:
            result["runs"][engine] = {"status": "rendered", **json.loads(meta.read_text())}
        (output / "comparison.json").write_text(json.dumps(result, indent=2) + "\n")
    if any(v["status"] != "rendered" for v in result["runs"].values()):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
