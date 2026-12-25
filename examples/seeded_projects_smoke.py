"""Public HTTP proof for the real regional Compose service; no mocked database."""
import json
from pathlib import Path
import sys
import urllib.request

base, mode, evidence = sys.argv[1:]
ids = {
    "example-russian-topo",
    "example-osm-overview",
    "example-usgs-civil",
    "example-european-topo",
}

def request(path, payload=None):
    raw = None if payload is None else json.dumps(payload).encode()
    req = urllib.request.Request(
        base + path, data=raw, method="GET" if raw is None else "PUT",
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(req, timeout=120) as response:
        return json.load(response)

def active(project_id):
    response = request("/api/projects/" + project_id)
    assert response["id"] == project_id and response["applied"] is True, response
    return response["active"]

def layer(nodes):
    for node in nodes:
        if node.get("children"):
            found = layer(node["children"])
            if found:
                return found
        elif "opacity" in node:
            return node

projects = request("/api/projects")
assert projects["enabled"] is True, projects
assert {p["id"] for p in projects["projects"]} == (set() if mode == "empty" else ids), projects
if mode == "empty":
    print("Explicit opt-out kept a fresh project store empty")
    raise SystemExit(0)

drafts = {}
for project_id in sorted(ids):
    prefix = "/api/projects/" + project_id
    drafts[project_id] = active(project_id)
    assert drafts[project_id]["sources"] and drafts[project_id]["nodes"]
    assert request(prefix + "/healthz")["status"] == "ok"
    assert request(prefix + "/layers"), project_id
assert len({d["title"] for d in drafts.values()}) == 4

path = Path(evidence)
if mode == "edit":
    project_id = "example-osm-overview"
    draft = drafts[project_id]
    draft["title"] += " — CI edit"
    first = layer(draft["nodes"])
    assert first is not None, draft
    first["opacity"] = 0.63
    request("/api/projects/" + project_id, draft)
    actual = active(project_id)
    assert actual["title"] == draft["title"] and layer(actual["nodes"])["opacity"] == 0.63
    drafts[project_id] = actual
    for other in ids - {project_id}:
        assert active(other) == drafts[other], other
    path.write_text(json.dumps(drafts))
    print("Default seed exposed four ready independent projects; edit in one did not change others")
elif mode == "retained":
    assert drafts == json.loads(path.read_text()), "Project settings changed during a server restart"
    print("All saved project settings were retained")
else:
    raise ValueError(mode)
