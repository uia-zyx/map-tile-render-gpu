"""Release-only GHCR publishing for RustMap Studio.

No package visibility changes, arbitrary registry, local data, or mutable tags.
The context-check subcommand is read-only except for disposable extracted files.
"""
from __future__ import annotations
import argparse
import io
import json
import math
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.parse
import urllib.request

REPOSITORY = "uia-zyx/rust-map-studio"
IMAGE = "ghcr.io/" + REPOSITORY
SOURCE = "https://github.com/" + REPOSITORY
VERSION = re.compile(r"v(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-[0-9A-Za-z]+(?:[.-][0-9A-Za-z]+)*)?\Z")
SHA = re.compile(r"[0-9a-f]{40}\Z")
DIGEST = re.compile(r"sha256:[0-9a-f]{64}\Z")
FAMILIES = ("cpu", "wgpu", "cuda", "importer")
VALIDATIONS = {
    "core": "ci.yml",
    "cuda": "cuda-compile.yml",
    "catalog": "data-catalog-import.yml",
    "direct": "regional-direct.yml",
    "regional": "regional-osm.yml",
    "profile": "postgres-auto-profile.yml",
    "sdk": "sdk.yml",
}
DEMO_FILES = tuple("data/" + name for name in (
    "buildings.geojson", "contours.geojson", "forest.geojson", "generate_demo.py",
    "points.geojson", "roads.geojson", "water.geojson",
))
ROOT_PATHS = (
    "Dockerfile", ".dockerignore", "Cargo.toml", "Cargo.lock", "src", "web",
    "examples/presets", "examples/tests/geometry_preparation_profile.rs", "tools/tegola-ipc/go.mod", "tools/tegola-ipc/go.sum", "tools/tegola-ipc/main.go", "tools/tegola-ipc/main_test.go", "LICENSE", "sdk/README.md", "sdk/examples/render_vector.rs", "config.json", "config.civil.example.json",
    "config.catalog.example.json", "docker/entrypoint.sh", *DEMO_FILES,
)
IMPORT_PATHS = tuple("examples/" + name for name in (
    ".dockerignore", "import/Dockerfile", "import/import.py", "import/regional_data.py",
    "import/resource-profile.sh", "import/flex.lua", "import/empty-query.sql", "import/config.json",
    "import/paper-background.geojson", "import/relief-colors.txt", "tests/test_regional_data.py",
    "tests/test_import_auto.py",
))
REVIEWED_EXACT_SHADER = "src/engine/oblique_pbr.wgsl"
REVIEWED_PBR_MAPS = {
    f"src/engine/material_assets/{material}-{channel}" for material in
    ("aerial_grass_rock", "forest_ground_04", "roof_tiles", "aerial_asphalt_01", "concrete_wall_005") for channel in
    ("diff.jpg", "normal.png", "rough.png", "height-ao.png")
}
REVIEWED_SCENE_TEXTURES = {"src/engine/scene_assets/leaf_cutout.png"}
REVIEWED_VENDOR_NOTICES = {"web/src/vendor/liquid-glass/LICENSE", "web/public/third-party/liquid-glass-LICENSE.txt", "web/public/third-party/three-LICENSE.txt"}
SOURCE_SUFFIXES = {".rs", ".cu", ".py", ".ts", ".tsx", ".css", ".html",
                   ".json", ".svg", ".md"}
DENY_PARTS = {"store", "projects", "node_modules", "dist", "target", ".git",
              "__pycache__", "secrets", "credentials", "private"}


class ReleaseError(RuntimeError):
    pass


def release_version(value: str) -> str:
    if not isinstance(value, str) or len(value) > 110 or not VERSION.fullmatch(value):
        raise ReleaseError("Expected a version tag vX.Y.Z or vX.Y.Z-rc.N (no latest/build metadata).")
    return value


def release_image(family: str, version: str) -> str:
    if family not in FAMILIES:
        raise ReleaseError("Unknown release image family.")
    return f"{IMAGE}:{family}-{release_version(version)}"


def run(args, *, check=True, capture=False, **kwargs):
    return subprocess.run([str(x) for x in args], check=check, text=capture,
                          capture_output=capture, **kwargs)


def git(*args):
    return run(["git", *args], capture=True).stdout.strip()


def validate_ref() -> tuple[str, str]:
    # Only the canonical repository's published Release event may publish.
    if (os.environ.get("GITHUB_ACTIONS") != "true" or
            os.environ.get("GITHUB_EVENT_NAME") != "release" or
            os.environ.get("GITHUB_REPOSITORY") != REPOSITORY):
        raise ReleaseError("This operation is restricted to the canonical published Release workflow.")
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    release = event.get("release", {})
    if event.get("action") != "published" or release.get("draft") is not False:
        raise ReleaseError("The Release must be explicitly published and not a draft.")
    version = release_version(release.get("tag_name"))
    revision = os.environ.get("GITHUB_SHA", "")
    if not SHA.fullmatch(revision) or git("rev-parse", "HEAD") != revision:
        raise ReleaseError("Checked out commit does not match the Release event.")
    if git("rev-parse", f"refs/tags/{version}^{{commit}}") != revision:
        raise ReleaseError("Release tag does not point to the exact event commit.")
    if run(["git", "merge-base", "--is-ancestor", revision, "refs/remotes/origin/main"],
           check=False).returncode:
        raise ReleaseError("Release commit is not in canonical main history.")
    return version, revision


def validation_status(runs: list[dict], revision: str) -> str:
    # Ignore PR runs, different SHAs, and reusable release jobs. The exact
    # trusted push/dispatch run must be the newest attempt for this workflow.
    eligible = [r for r in runs if r.get("head_sha") == revision and
                r.get("event") in ("push", "workflow_dispatch")]
    if not eligible:
        return "missing"
    latest = max(eligible, key=lambda r: (r.get("run_number", 0), r.get("run_attempt", 0), r.get("id", 0)))
    if latest.get("status") != "completed":
        return "pending"
    return "success" if latest.get("conclusion") == "success" else "failed"


def query_validation(workflow: str, revision: str, token: str) -> str:
    query = urllib.parse.urlencode({"head_sha": revision, "per_page": 100})
    url = f"https://api.github.com/repos/{REPOSITORY}/actions/workflows/{workflow}/runs?{query}"
    request = urllib.request.Request(url, headers={"Authorization": "Bearer " + token,
        "Accept": "application/vnd.github+json", "X-GitHub-Api-Version": "2022-11-28",
        "User-Agent": "RustMap-Studio-release-gate"})
    with urllib.request.urlopen(request, timeout=30) as response:
        payload = json.load(response)
    if not isinstance(payload.get("workflow_runs"), list):
        raise ReleaseError("Invalid GitHub Actions validation response.")
    return validation_status(payload["workflow_runs"], revision)


def gate():
    version, revision = validate_ref()
    token = os.environ["GH_TOKEN"]
    deadline = time.monotonic() + 20*60
    while True:
        states = {key: query_validation(file, revision, token) for key, file in VALIDATIONS.items()}
        print("Exact release validation states:", json.dumps(states), flush=True)
        if "pending" not in states.values():
            break
        if time.monotonic() >= deadline:
            raise ReleaseError("Exact validation is still running; rerun release workflow after completion.")
        time.sleep(30)
    # Caller invokes only missing/failed validation workflows. Publish job
    # requires either this exact success evidence or a successful fresh call.
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print("version="+version, file=output)
        print("revision="+revision, file=output)
        for key, state in states.items():
            print(f"{key}={'true' if state == 'success' else 'false'}", file=output)


def allowed_path(name: str, importer: bool) -> bool:
    path = PurePosixPath(name)
    if path.is_absolute() or ".." in path.parts:
        return False
    if importer:
        return name in IMPORT_PATHS
    if name in ROOT_PATHS and name not in ("src", "web", "examples/presets"):
        return True
    if (any(p.lower() in DENY_PARTS or p.lower().startswith(".env") for p in path.parts)
            or any(p.startswith(".") for p in path.parts if p != ".gitignore")):
        return False
    if name.startswith(("src/", "web/", "examples/presets/")):
        return name in REVIEWED_VENDOR_NOTICES or name == REVIEWED_EXACT_SHADER or name in REVIEWED_PBR_MAPS or name in REVIEWED_SCENE_TEXTURES or path.suffix.lower() in SOURCE_SUFFIXES or path.name == ".gitignore"
    return False


def prepare_context(revision: str, destination: Path, importer: bool) -> Path:
    if not SHA.fullmatch(revision):
        raise ReleaseError("Invalid Git revision.")
    paths = IMPORT_PATHS if importer else ROOT_PATHS
    listing = subprocess.check_output(["git", "ls-tree", "-r", "-z", revision, "--", *paths])
    names = []
    for record in listing.split(b"\0"):
        if not record:
            continue
        metadata, raw_name = record.split(b"\t", 1)
        mode, kind, _ = metadata.split()
        name = raw_name.decode("utf-8")
        if mode not in (b"100644", b"100755") or kind != b"blob" or not allowed_path(name, importer):
            raise ReleaseError("Unreviewed release-context path: " + name)
        names.append(name)
    required = set(IMPORT_PATHS if importer else [p for p in ROOT_PATHS if p not in ("src", "web", "examples/presets")])
    if not required.issubset(names) or (not importer and not all(any(n.startswith(d+"/") for n in names)
            for d in ("src", "web", "examples/presets"))):
        raise ReleaseError("Required reviewed source or fixture missing from release context.")
    destination.mkdir(parents=True, exist_ok=False)
    archive = subprocess.check_output(["git", "archive", "--format=tar", revision, *paths])
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:") as tar:
        for member in tar.getmembers():
            path = PurePosixPath(member.name)
            if path.is_absolute() or ".." in path.parts or not (member.isfile() or member.isdir()):
                raise ReleaseError("Invalid release archive member.")
            if member.isfile() and member.name not in names:
                raise ReleaseError("Unexpected release archive file.")
        tar.extractall(destination)
    return destination / "examples" if importer else destination


def inspect_digest(name: str, *, missing_ok=False) -> str | None:
    result = run(["docker", "buildx", "imagetools", "inspect", name], check=False, capture=True)
    if result.returncode:
        error = (result.stderr or "").lower()
        # Missing manifest is the only acceptable preflight failure. Auth,
        # permission or transient registry errors never grant overwrite.
        if (missing_ok and ("manifest unknown" in error or "not found" in error)
                and not any(word in error for word in ("unauthorized", "denied", "forbidden", "timeout"))):
            return None
        raise ReleaseError("Unable to verify registry image manifest: " + name)
    match = re.search(r"^Digest:\s+(sha256:[0-9a-f]{64})\s*$", result.stdout, re.MULTILINE)
    if not match:
        raise ReleaseError("Registry returned no verified image digest.")
    return match.group(1)


def preflight(version: str):
    for family in FAMILIES:
        if inspect_digest(release_image(family, version), missing_ok=True) is not None:
            raise ReleaseError("Release version tag already exists; refusing overwrite: " + release_image(family, version))


def build_digest(context: Path, kind: str, version: str, revision: str, metadata: Path) -> str:
    file = context / ("import/Dockerfile" if kind == "importer" else "Dockerfile")
    args = ["docker", "buildx", "build", "--platform", "linux/amd64", "--file", file,
            "--label", f"org.opencontainers.image.source={SOURCE}",
            "--label", f"org.opencontainers.image.version={version}",
            "--label", f"org.opencontainers.image.revision={revision}",
            "--label", f"org.rustmap.family={kind}",
            "--output", f"type=image,name={IMAGE},push-by-digest=true,name-canonical=true,push=true",
            "--metadata-file", metadata]
    if kind != "importer":
        args += ["--target", "cuda" if kind == "cuda" else "default"]
    run([*args, context])
    digest = json.loads(metadata.read_text()).get("containerimage.digest", "")
    if not DIGEST.fullmatch(digest):
        raise ReleaseError("BuildKit did not return a valid image digest.")
    return digest


def smoke_3d(base: str, backend="cpu-reference"):
    """Read packaged V17 capabilities and real bytes from native server."""
    def read(path, timeout=60):
        with urllib.request.urlopen(base+path, timeout=timeout) as response:
            return response.read(4*1024*1024), response.headers
    health=json.loads(read("/healthz")[0])
    cap=json.loads(read("/tiles3d/capabilities")[0])
    if not cap.get("enabled") or cap.get("renderer")!=backend:
        raise ReleaseError("Packaged 3D renderer mismatch: "+backend)
    if not {"day","bright","dawn","sunset","night"}.issubset(cap["lighting"]):
        raise ReleaseError("Packaged solar profile support missing.")
    if not {"auto","cumulus","stratus","cirrus","cumulonimbus"}.issubset(cap["weather"]["cloud_types"]):
        raise ReleaseError("Packaged volumetric cloud profile support missing.")
    if backend.startswith("wgpu-"):
        if not cap.get("pbr") or not backend.endswith("-software"):
            raise ReleaseError("Packaged hosted WGPU oracle must be software Vulkan.")
    elif not cap["raytrace"]["available"] or cap["raytrace"]["hardware"]:
        raise ReleaseError("Packaged CPU BVH capability missing or misclassified.")
    view=health["view"];z=17;n=1<<z
    x=int((view["lon"]+180)/360*n)
    y=int((1-math.asinh(math.tan(math.radians(view["lat"])))/math.pi)/2*n)
    path=f"/tiles3d/{z}/{x}/{y}.png?quality=performance&tilt=30"
    day,h=read(path+"&lighting=day")
    dawn,h2=read(path+"&lighting=dawn")
    if day==dawn or not all(p.startswith(b"\x89PNG\r\n\x1a\n") for p in (day,dawn)):
        raise ReleaseError("Packaged solar profile did not return distinct PNGs.")
    if any(v.get("X-Map-3D-Backend")!=backend for v in (h,h2)):
        raise ReleaseError("Packaged PNG backend diagnostic mismatch.")
    if backend=="cpu-reference":
        cloud,h3=read(path+"&weather=cloudy&cloud_type=cirrus&weather_intensity=75")
        if not cloud.startswith(b"\x89PNG\r\n\x1a\n") or h3.get("X-Map-3D-Cloud-Type")!="cirrus" or cloud==day:
            raise ReleaseError("Packaged cloud rendering diagnostic mismatch.")
    print("Validated packaged 3D profiles:",backend,flush=True)

def smoke_image(kind: str, digest: str, version: str, revision: str):
    name = IMAGE + "@" + digest
    run(["docker", "pull", name])
    image = json.loads(run(["docker", "image", "inspect", "--format", "{{json .}}", name], capture=True).stdout)
    labels = image.get("Config", {}).get("Labels") or {}
    if (image.get("Os") != "linux" or image.get("Architecture") != "amd64" or
            labels.get("org.opencontainers.image.source") != SOURCE or
            labels.get("org.opencontainers.image.version") != version or
            labels.get("org.opencontainers.image.revision") != revision or
            labels.get("org.rustmap.family") != kind):
        raise ReleaseError("Built image platform/provenance mismatch: " + kind)
    if kind == "importer":
        run(["docker", "run", "--rm", "--entrypoint", "python3", name,
             "-m", "unittest", "-q", "test_regional_data", "test_import_auto"])
        return
    if kind == "cuda":
        # Hosted runners do not have a physical NVIDIA GPU. Existing CUDA
        # validation compiles the kernel and CPU oracle; check packaged modules.
        run(["docker", "run", "--rm", "--entrypoint", "/bin/sh", name, "-ec",
             "test -s /usr/local/share/map-tile-render-gpu/map-raster.ptx && test -s /usr/local/share/map-tile-render-gpu/map-raster-sm89.cubin"])
        return
    # Real packaged CPU server + synthetic built-in demo, never a user store.
    container = run(["docker", "run", "-d", "-p", "127.0.0.1::8080",
        "-e", "MAP_RENDERER=cpu", "-e", "MAP_REQUIRE_HARDWARE_GPU=0", "-e", "MAP_OBLIQUE_BACKEND=cpu", name], capture=True).stdout.strip()
    if not re.fullmatch(r"[0-9a-f]{12,64}", container):
        raise ReleaseError("Unexpected smoke container ID.")
    try:
        address = run(["docker", "port", container, "8080/tcp"], capture=True).stdout.strip()
        if not re.fullmatch(r"127\.0\.0\.1:[0-9]+", address):
            raise ReleaseError("Unexpected smoke port.")
        base = "http://" + address
        for _ in range(60):
            try:
                with urllib.request.urlopen(base+"/healthz",timeout=3) as response:
                    health=json.load(response)
                if health.get("status")=="ok" and health.get("backend")=="cpu":
                    break
            except OSError:
                pass
            time.sleep(1)
        else:
            raise ReleaseError("Packaged CPU renderer did not become ready.")
        with urllib.request.urlopen(base+"/",timeout=10) as response:
            if b'id="root"' not in response.read(2*1024*1024):
                raise ReleaseError("Packaged Studio UI missing.")
        view=health["view"];z=14;n=1<<z
        x=int((view["lon"]+180)/360*n)
        y=int((1-math.asinh(math.tan(math.radians(view["lat"])))/math.pi)/2*n)
        with urllib.request.urlopen(f"{base}/tiles/roads/{z}/{x}/{y}.png?renderer=cpu",timeout=20) as response:
            if not response.read(2*1024*1024).startswith(b"\x89PNG\r\n\x1a\n"):
                raise ReleaseError("Packaged demo renderer did not return a PNG.")
        smoke_3d(base)
        run(["docker","exec",container,"sh","-ec",
             "test -s /usr/share/doc/rustmap-studio/material-assets.json && test -s /usr/share/doc/rustmap-studio/scene-assets/leaf_cutout_provenance.json"])
    finally:
        run(["docker", "rm", "-f", container], check=False)

    # The same packaged normal image must initialize its actual WGPU renderer;
    # explicitly select software Vulkan and never claim physical hardware.
    container=run(["docker","run","-d","-p","127.0.0.1::8080",
        "-e","MAP_RENDERER=cpu","-e","MAP_OBLIQUE_BACKEND=wgpu",
        "-e","MAP_GPU_BACKEND=vulkan","-e","MAP_GPU_VENDOR=any",
        "-e","MAP_REQUIRE_HARDWARE_GPU=0",name],capture=True).stdout.strip()
    if not re.fullmatch(r"[0-9a-f]{12,64}",container):
        raise ReleaseError("Unexpected packaged WGPU container ID.")
    try:
        address=run(["docker","port",container,"8080/tcp"],capture=True).stdout.strip()
        if not re.fullmatch(r"127\.0\.0\.1:[0-9]+",address):
            raise ReleaseError("Unexpected WGPU smoke port.")
        base="http://"+address
        for _ in range(60):
            try:
                with urllib.request.urlopen(base+"/healthz",timeout=3) as response:
                    if json.load(response).get("status")=="ok":break
            except OSError:pass
            time.sleep(1)
        else:raise ReleaseError("Packaged WGPU renderer not ready.")
        smoke_3d(base,"wgpu-vulkan-software")
    finally:
        run(["docker","rm","-f",container],check=False)


def publish():
    version, revision = validate_ref()
    preflight(version)
    with tempfile.TemporaryDirectory(prefix="rustmap-release-") as work:
        root=Path(work)
        standard=prepare_context(revision,root/"renderer",False)
        importer=prepare_context(revision,root/"importer",True)
        digests={}
        for kind, context in (("standard",standard),("cuda",standard),("importer",importer)):
            digest=build_digest(context,kind,version,revision,root/(kind+".json"))
            smoke_image(kind,digest,version,revision)
            digests[kind]=digest
        # No version tag exists until all exact images were built and tested.
        # GHCR does not provide an atomic multi-tag transaction; recheck every
        # destination immediately before promotion and verify each final digest.
        preflight(version)
        final={"cpu":digests["standard"],"wgpu":digests["standard"],
               "cuda":digests["cuda"],"importer":digests["importer"]}
        summary=Path(os.environ["GITHUB_STEP_SUMMARY"])
        with summary.open("a",encoding="utf-8") as out:
            print("### Validated RustMap Studio release image digests",file=out)
            print(f"Commit: `{revision}`",file=out)
            for family,digest in final.items():
                print(f"- `{release_image(family,version)}` → `{digest}`",file=out)
        for family,digest in final.items():
            tag=release_image(family,version)
            run(["docker","buildx","imagetools","create","--prefer-index=false","--tag",tag,IMAGE+"@"+digest])
            if inspect_digest(tag)!=digest:
                raise ReleaseError("Published tag digest differs from the validated build: "+tag)


def main(argv=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command",choices=("gate","publish","context-check"))
    args=parser.parse_args(argv)
    try:
        if args.command=="gate":gate()
        elif args.command=="publish":publish()
        else:
            revision=git("rev-parse","HEAD")
            with tempfile.TemporaryDirectory(prefix="rustmap-context-check-") as work:
                root=Path(work)
                for importer in (False,True):
                    path=prepare_context(revision,root/("import" if importer else "renderer"),importer)
                    print(path.name,"reviewed files",sum(p.is_file() for p in path.rglob("*")))
        return 0
    except (ReleaseError,OSError,ValueError,KeyError,subprocess.CalledProcessError) as error:
        print("Release validation failed:",error,file=sys.stderr)
        return 2


if __name__=="__main__":
    sys.exit(main())
