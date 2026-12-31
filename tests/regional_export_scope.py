"""Use the exact saved regional CI project for managed atlas/WMS proof.

The root configuration intentionally has no Tegola generation. The preceding
full-region smoke already clones and verifies the unchanged configured style;
reopen that same project and repeat the activation/readiness gate rather than
falling back to direct SQL or reducing the layer list.
"""
from pathlib import Path
import sys

FULL_REGION_PROJECT = "ci-tegola-full-region"
TULA_PROBE = (37.6408828308, 54.1982493992)

def regional_export_scope(base, source, gate_factory=None):
    base = base.rstrip("/")
    if source != "tula":
        # Synthetic/non-regional diagnostics have no managed regional DB.
        return base, None
    if gate_factory is None:
        sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples" / "tests"))
        from tegola_regional_gate import RegionalGate
        gate_factory = RegionalGate
    gate = gate_factory(base)
    prefix = gate.clone_configured(key=FULL_REGION_PROJECT, probe=TULA_PROBE)
    assert prefix == "/api/projects/" + FULL_REGION_PROJECT
    return base + prefix, gate
