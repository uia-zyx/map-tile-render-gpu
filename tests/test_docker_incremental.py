"""Dockerfile dependency-boundary guards; no Docker daemon required.

Real BuildKit cache hits are checked by packaged Docker CI/runtime builds;
these tests prevent accidentally broadening stage inputs or removing the
persistent developer target cache while keeping package release flags intact.
"""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
TEXT = (ROOT / "Dockerfile").read_text()


def stage(name):
    match = re.search(
        rf"(?m)^FROM [^\n]+ AS {name}\n(.*?)(?=^FROM |\Z)", TEXT, re.S | re.M)
    if not match:
        raise AssertionError(f"missing stage {name}")
    return match.group(1)


class DockerIncrementalTests(unittest.TestCase):
    def test_native_stage_excludes_studio_source_and_keeps_target(self):
        native = stage("build")
        self.assertIn("RUN cargo fetch --locked", native)
        self.assertLess(native.index("RUN cargo fetch"), native.index("COPY src src"))
        self.assertNotIn("COPY web/ ./", native)
        self.assertNotIn("COPY web/src", native)
        self.assertIn("id=rustmap-target-rust189,target=/app/target,sharing=locked", native)
        self.assertIn("cargo build --release --locked --bin map-tile-render-gpu", native)
        self.assertIn("target/release/map-tile-render-gpu /out/map-tile-render-gpu", native)

    def test_go_and_npm_cache_stages_remain_independent(self):
        go, web = stage("tegola-build"), stage("web-build")
        self.assertLess(go.index("go mod download"), go.index("COPY tools/tegola-ipc/*.go"))
        self.assertIn("id=rustmap-go123-build,target=/root/.cache/go-build,sharing=locked", go)
        self.assertIn("go build -mod=readonly", go)
        self.assertLess(web.index("npm ci"), web.index("COPY web/ ./"))
        self.assertIn("target=/root/.npm,sharing=locked", web)
        self.assertNotIn("COPY src", web)

    def test_runtime_setup_precedes_independent_artifact_layers(self):
        runtime = stage("runtime")
        first_artifact = runtime.index("COPY --link")
        self.assertNotRegex(runtime[first_artifact:], r"(?m)^RUN ")
        for source, target in (
            ("build", "/usr/local/bin/map-tile-render-gpu"),
            ("tegola-build", "/usr/local/bin/rms-tegola-ipc"),
            ("web-build", "/app/web/dist"),
        ):
            self.assertRegex(runtime, rf"(?m)^COPY --link --from={source} [^\n]+ {target}$")
        self.assertIn("COPY --link --from=cuda-kernel", stage("cuda"))
        self.assertIn("USER renderer", runtime)
        self.assertIn('ENTRYPOINT ["/usr/local/bin/map-entrypoint"]', runtime)


if __name__ == "__main__":
    unittest.main()
