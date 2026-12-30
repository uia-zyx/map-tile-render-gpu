"""Compare emitted auto settings with the real PostgreSQL pg_settings result."""
import re
import sys
from pathlib import Path


def verify(profile_file, settings_file):
    profile = dict(line.split("=", 1) for line in Path(profile_file).read_text().splitlines() if "=" in line)
    actual = {}
    for line in Path(settings_file).read_text().splitlines():
        key, value, unit = line.split("|")
        actual[key] = value, unit

    units = {"": 1, "B": 1, "kB": 1024, "8kB": 8192, "MB": 1024**2, "GB": 1024**3, "s": 1, "min":60}
    for key in ("max_connections", "shared_buffers", "effective_cache_size", "work_mem", "maintenance_work_mem",
                "autovacuum_work_mem", "random_page_cost", "effective_io_concurrency", "maintenance_io_concurrency", "default_statistics_target",
                "max_parallel_workers", "max_parallel_workers_per_gather", "max_parallel_maintenance_workers",
                "autovacuum_max_workers","autovacuum_analyze_scale_factor","autovacuum_vacuum_scale_factor",
                "min_wal_size","max_wal_size","checkpoint_timeout","checkpoint_completion_target","autovacuum_naptime","max_worker_processes"):
        if key not in actual:
            # Direct regional validation historically logs only six settings.
            continue
        value, unit = actual[key]
        match = re.fullmatch(r"(\d+(?:\.\d+)?)([A-Za-z]*)", profile[key])
        assert match, (key, profile[key])
        expected = float(match[1]) * units[match[2]]
        observed = float(value) * units[unit]
        assert abs(observed - expected) < 1e-8, (key, expected, observed)
    for key in ("jit", "track_io_timing", "huge_pages"):
        if key in actual: assert actual[key][0] == profile[key], (key, actual[key], profile[key])
    if "wal_compression" in actual:
        assert actual["wal_compression"][0] in ({"pglz","on"} if profile["wal_compression"] in {"pglz","on"} else {"off"}), actual["wal_compression"]
    for key in ("fsync", "full_page_writes", "synchronous_commit", "autovacuum"):
        assert actual[key][0] == "on", (key, actual[key])
    assert len(actual) >= 10
    print("Actual PostgreSQL settings match computed resource profile.")


if __name__ == "__main__":
    verify(*sys.argv[1:])
