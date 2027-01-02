"""Opt-in, authenticated loopback-only Blender operator panel. No RustMap server changes."""
import argparse
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import re
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import uuid

from local_job import DEVICES, ENGINES, expected_files, scene_request, verify_job

BASE = Path(__file__).resolve().parent
BODY_LIMIT = 16384
TERMINAL = {"rendered", "failed", "cancelled"}
CSP = "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; img-src blob:; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"


def validate_payload(value, port):
    fields = {"z", "x", "y", "project", "layers", "dem", "engine", "device", "denoise", "view", "size", "samples", "fresh"}
    if not isinstance(value, dict) or set(value) != fields:
        raise ValueError("Invalid job fields")
    for key in ("z", "x", "y", "size", "samples"):
        if type(value[key]) is not int:
            raise ValueError(f"{key} must be an integer")
    for key in ("engine", "device", "view", "dem"):
        if not isinstance(value[key], str):
            raise ValueError(f"{key} must be text")
    if type(value["denoise"]) is not bool or type(value["fresh"]) is not bool:
        raise ValueError("Denoise and fresh must be boolean")
    if value["project"] is not None and not isinstance(value["project"], str):
        raise ValueError("Invalid project slug")
    layers = value["layers"]
    if not isinstance(layers, list) or not all(isinstance(v, str) for v in layers):
        raise ValueError("Invalid layer IDs")
    if value["engine"] not in ENGINES or value["device"] not in DEVICES or value["view"] not in ("nadir", "oblique"):
        raise ValueError("Unsupported renderer, device or camera")
    if not 64 <= value["size"] <= 8192 or not 1 <= value["samples"] <= 4096:
        raise ValueError("Size must be 64–8192 and samples 1–4096")
    scene_request(port, value["project"], value["z"], value["x"], value["y"], layers, value["dem"])
    return value


class Operator:
    def __init__(self, session, rustmap_port, max_glb_mib, fetch_timeout, render_timeout):
        self.session = session
        self.jobs = session / "jobs"
        self.jobs.mkdir(mode=0o700)
        self.logs = session / "logs"
        self.logs.mkdir(mode=0o700)
        self.rustmap_port = rustmap_port
        self.max_glb_mib = max_glb_mib
        self.fetch_timeout = fetch_timeout
        self.render_timeout = render_timeout
        self.lock = threading.Lock()
        self.current = None
        self.can_cancel = os.name == "posix" and hasattr(os, "killpg")

    def capabilities(self):
        return {"experimental": True, "blender_available": shutil.which("blender") is not None,
                "engines": ENGINES, "requested_cycles_devices": DEVICES, "physical_gpu_verified": False,
                "cancel": self.can_cancel, "rustmap_port": self.rustmap_port, "render_timeout": self.render_timeout,
                "max_glb_mib": self.max_glb_mib, "concurrency": 1}

    def start(self, value):
        value = validate_payload(value, self.rustmap_port)
        if not self.capabilities()["blender_available"]:
            raise RuntimeError("Blender executable not found on operator host")
        with self.lock:
            if self.current and self.current["state"] not in TERMINAL:
                raise RuntimeError("A Blender job is already running")
            ident = uuid.uuid4().hex
            log_path = self.logs / f"{ident}.log"
            command = [sys.executable, str(BASE / "local_job.py"), str(value["z"]), str(value["x"]), str(value["y"]),
                       "--port", str(self.rustmap_port), "--job-root", str(self.jobs), "--engine", value["engine"],
                       "--cycles-device", value["device"], "--dem", value["dem"], "--view", value["view"],
                       "--size", str(value["size"]), "--samples", str(value["samples"]),
                       "--max-glb-mib", str(self.max_glb_mib), "--fetch-timeout", str(self.fetch_timeout),
                       "--render-timeout", str(self.render_timeout)]
            if value["project"]:
                command.extend(("--project", value["project"]))
            for layer in value["layers"]:
                command.extend(("--layer", layer))
            if not value["denoise"]:
                command.append("--no-denoise")
            if value["fresh"]:
                command.append("--fresh")
            with log_path.open("xb") as log:
                proc = subprocess.Popen(command, cwd=self.session, stdout=log, stderr=subprocess.STDOUT,
                                        start_new_session=self.can_cancel)
            job = {"id": ident, "state": "running", "proc": proc, "log": log_path, "engine": value["engine"],
                   "result": None, "summary": None, "cancel_requested": False}
            self.current = job
            thread = threading.Thread(target=self.monitor, args=(job,), daemon=True)
            job["thread"] = thread
            thread.start()
            return ident

    @staticmethod
    def tail(path):
        with path.open("rb") as f:
            end = f.seek(0, os.SEEK_END)
            f.seek(max(0, end - 8192))
            return f.read().decode(errors="replace")

    def monitor(self, job):
        code = job["proc"].wait()
        with self.lock:
            if job["cancel_requested"]:
                # Session belongs exclusively to this panel; no other worker uses its private staging root.
                for temporary in self.jobs.glob(".rustmap-job-*"):
                    if temporary.is_dir() and not temporary.is_symlink():
                        shutil.rmtree(temporary, ignore_errors=True)
                job["state"] = "cancelled"
                job["summary"] = {"message": "Job cancelled; completed cache entries were preserved"}
                return
            if code != 0:
                job["state"] = "failed"
                try:
                    detail = self.tail(job["log"])
                except OSError:
                    detail = "Worker error log unavailable"
                job["summary"] = {"message": detail, "exit_code": code}
                return
            try:
                output = json.loads(self.tail(job["log"]).strip().splitlines()[-1])
                result = Path(output["directory"])
                if result.parent != self.jobs or result.is_symlink() or result.resolve().parent != self.jobs:
                    raise ValueError("Unexpected result path")
                manifest = json.loads((result / "manifest.json").read_text())
                verify_job(result, manifest["identity"], expected_files(job["engine"]))
                runs = manifest["result"]["runs"]
                job["result"] = result
                job["summary"] = {"cache_status": output["status"], "source_sha256": manifest["provenance"]["sha256"],
                                  "source_generator": manifest["provenance"]["source_generator"],
                                  "terrain": manifest["provenance"]["headers"].get("x-map-3d-terrain-surface"),
                                  "grounding": manifest["provenance"]["headers"].get("x-map-3d-terrain-grounding"),
                                  "runs": {e: {key: run[key] for key in ("device", "blender", "size", "samples", "denoise", "source_faces", "render_seconds")}
                                           for e, run in runs.items()}, "directory": result.name}
                job["state"] = "rendered"
            except (OSError, ValueError, KeyError, IndexError, TypeError) as exc:
                job["state"] = "failed"
                job["summary"] = {"message": f"Renderer output validation failed: {exc}"}

    def status(self):
        with self.lock:
            if self.current is None:
                return {"state": "idle"}
            return {key: self.current[key] for key in ("id", "state", "summary")}

    def cancel(self, ident):
        with self.lock:
            job = self.current
            if not self.can_cancel:
                raise RuntimeError("Process-tree cancellation not supported on this host")
            if not job or job["id"] != ident or job["state"] != "running" or job["proc"].poll() is not None:
                raise RuntimeError("This job cannot be cancelled")
            try:
                os.killpg(job["proc"].pid, signal.SIGKILL)
            except ProcessLookupError:
                raise RuntimeError("Job already finished") from None
            job["cancel_requested"] = True
            job["state"] = "cancelling"

    def preview(self, ident, engine):
        with self.lock:
            job = self.current
            if not job or job["id"] != ident or job["state"] != "rendered" or engine not in job["summary"]["runs"]:
                raise FileNotFoundError("Preview not available")
            path = job["result"] / "result" / f"{engine}.png"
            if path.is_symlink() or path.parent.is_symlink() or path.resolve().parent != job["result"] / "result" or not path.is_file():
                raise FileNotFoundError("Preview not available")
            return path

    def close(self):
        job = self.status()
        if job["state"] == "running" and self.can_cancel:
            try:
                self.cancel(job["id"])
            except RuntimeError:
                pass
        if self.current and self.can_cancel:
            self.current["thread"].join(timeout=10)
        elif job["state"] not in TERMINAL and job["state"] != "idle":
            print("Active job will continue to its configured deadline; cancellation is unavailable on this host", file=sys.stderr)


class Handler(BaseHTTPRequestHandler):
    server_version = "RustMapBlenderLab"

    def setup(self):
        super().setup()
        self.connection.settimeout(15)

    def log_message(self, fmt, *args):
        pass  # No authorization header or token is logged.

    def write_headers(self, status, content_type, length):
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(length))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Security-Policy", CSP)
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("X-Frame-Options", "DENY")
        self.send_header("Permissions-Policy", "camera=(), microphone=(), geolocation=()")
        self.end_headers()

    def send_bytes(self, status, content_type, data):
        self.write_headers(status, content_type, len(data))
        self.wfile.write(data)

    def json(self, status, value):
        self.send_bytes(status, "application/json; charset=utf-8", json.dumps(value, ensure_ascii=False).encode())

    def valid_host(self):
        if self.headers_in("Host") != self.server.host:
            self.json(403, {"error": "Invalid local Host"})
            return False
        return True

    def headers_in(self, name):
        values = self.headers.get_all(name, [])
        return values[0] if len(values) == 1 else ""

    def authorized(self, mutation=False):
        expected = f"Bearer {self.server.token}".encode()
        if not secrets.compare_digest(self.headers_in("Authorization").encode(errors="replace"), expected):
            self.json(401, {"error": "Missing or invalid operator token"})
            return False
        if mutation and self.headers_in("Origin") != f"http://{self.server.host}":
            self.json(403, {"error": "Invalid local Origin"})
            return False
        return True

    def do_GET(self):
        if not self.valid_host():
            return
        if self.path in ("/", "/panel.js"):
            name, mime = ("panel.html", "text/html; charset=utf-8") if self.path == "/" else ("panel.js", "text/javascript; charset=utf-8")
            self.send_bytes(200, mime, (BASE / name).read_bytes())
            return
        if not self.authorized():
            return
        if self.path == "/api/capabilities":
            self.json(200, self.server.operator.capabilities())
        elif self.path == "/api/job":
            self.json(200, self.server.operator.status())
        elif match := re.fullmatch(r"/api/job/([0-9a-f]{32})/preview/(cycles|eevee)", self.path):
            try:
                path = self.server.operator.preview(*match.groups())
                with path.open("rb") as f:
                    if f.read(8) != b"\x89PNG\r\n\x1a\n":
                        raise FileNotFoundError("Invalid PNG")
                    f.seek(0)
                    self.write_headers(200, "image/png", os.fstat(f.fileno()).st_size)
                    shutil.copyfileobj(f, self.wfile)
            except FileNotFoundError:
                self.json(404, {"error": "Preview not available"})
        else:
            self.json(404, {"error": "Unknown panel route"})

    def do_POST(self):
        if not self.valid_host() or not self.authorized(mutation=True):
            return
        try:
            if self.headers.get_all("Transfer-Encoding") or not self.headers_in("Content-Type") or self.headers.get_content_type() != "application/json":
                raise ValueError("Expected bounded JSON body")
            size = int(self.headers_in("Content-Length"))
            if not 0 < size <= BODY_LIMIT:
                raise ValueError("Invalid JSON body length")
            body = self.rfile.read(size)
            if len(body) != size:
                raise ValueError("Incomplete JSON body")
            value = json.loads(body)
            if self.path == "/api/job":
                self.json(202, {"id": self.server.operator.start(value), "state": "running"})
            elif self.path == "/api/job/cancel" and isinstance(value, dict) and set(value) == {"id"} and isinstance(value["id"], str):
                self.server.operator.cancel(value["id"])
                self.json(202, {"state": "cancelling"})
            else:
                self.json(404, {"error": "Unknown panel route"})
        except (ValueError, TypeError) as exc:
            self.json(400, {"error": str(exc)})
        except RuntimeError as exc:
            self.json(409, {"error": str(exc)})
        except OSError:
            self.json(500, {"error": "Could not launch local Blender job"})


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--rustmap-port", type=int, default=8082)
    p.add_argument("--port", type=int, default=0, help="Panel loopback port (0 selects a free port)")
    p.add_argument("--job-root", type=Path, required=True, help="Private operator output directory")
    p.add_argument("--max-glb-mib", type=int, default=512)
    p.add_argument("--fetch-timeout", type=int, default=120)
    p.add_argument("--render-timeout", type=int, default=3600)
    a = p.parse_args()
    if not 1 <= a.rustmap_port <= 65535 or not 0 <= a.port <= 65535 or min(a.max_glb_mib, a.fetch_timeout, a.render_timeout) < 1:
        p.error("Invalid port, capacity or deadline")
    root = a.job_root.resolve()
    root.mkdir(parents=True, exist_ok=True, mode=0o700)
    session = Path(tempfile.mkdtemp(prefix="panel-", dir=root))
    operator = Operator(session, a.rustmap_port, a.max_glb_mib, a.fetch_timeout, a.render_timeout)
    with ThreadingHTTPServer(("127.0.0.1", a.port), Handler) as server:
        server.host = f"127.0.0.1:{server.server_port}"
        server.token = secrets.token_urlsafe(32)
        server.operator = operator
        print(f"Open http://{server.host}/#token={server.token}", flush=True)
        print(f"Private job session: {session}", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass
        finally:
            operator.close()


if __name__ == "__main__":
    main()
