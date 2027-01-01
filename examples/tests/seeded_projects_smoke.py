"""Public HTTP proof for the real regional Compose service; no mocked database."""
import json
import copy
import math
from pathlib import Path
import sys
import urllib.request

base, mode, evidence = sys.argv[1:]
ids = {
    "example-russian-topo",
    "example-osm-overview",
    "example-usgs-civil",
    "example-european-topo",
    "example-city-light",
    "example-city-night",
    "example-soviet-civil",
    "example-swiss-topo",
    "example-us-topo",
}

scene_ids={"scene-natural","scene-aerial","scene-cartographic","scene-night","scene-terrain",
           "scene-mineral","scene-slate","scene-silver","scene-alpine","scene-spring","scene-autumn",
           "scene-frost","scene-arid","scene-coast","scene-urban","scene-ruby"}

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

def layer(nodes, layer_id=None):
    for node in nodes:
        if node.get("children"):
            found = layer(node["children"], layer_id)
            if found:
                return found
        elif "opacity" in node and (layer_id is None or node["id"] == layer_id):
            return node

projects = request("/api/projects")
assert projects["enabled"] is True, projects
actual_ids={p["id"] for p in projects["projects"]}
if mode=="retained":actual_ids.discard("ci-tegola-configured")
if mode=="retained-with-test-projects":
    actual_ids={p for p in actual_ids if not p.startswith("ci-")}
if mode!="empty":
    assert projects.get("default_project")=="example-tegola-base",projects
    actual_ids.remove("example-tegola-base")
assert actual_ids == (set() if mode == "empty" else ids | scene_ids), projects
if mode == "empty":
    print("Explicit opt-out kept a fresh project store empty")
    raise SystemExit(0)

drafts = {}
for project_id in sorted(ids | scene_ids):
    prefix = "/api/projects/" + project_id
    drafts[project_id] = active(project_id)
    assert drafts[project_id]["sources"] and drafts[project_id]["nodes"]
    assert request(prefix + "/healthz")["status"] == "ok"
    assert request(prefix + "/layers"), project_id
assert len({d["title"] for d in drafts.values()}) == len(ids | scene_ids)
# The fully materialized native regional drafts must differ in palette only,
# not in sources, filters, visibility, layer order, dimensions or asset LOD.
def scene_contract(draft):
    value=copy.deepcopy(draft)
    value.pop("title",None)
    def scrub(nodes):
        for node in nodes:
            if node.get("children"):scrub(node["children"])
            elif "style" in node:
                s=node["style"]
                for key in ("fill","stroke","point"):
                    if isinstance(s.get(key),list):s[key][:3]=[0,0,0]
                if isinstance(s.get("scene3d"),dict):s["scene3d"].pop("color",None)
    scrub(value["nodes"])
    return value
canonical_scene=scene_contract(drafts["scene-natural"])
for key in scene_ids:assert scene_contract(drafts[key])==canonical_scene,(key,"stock scene geometry/source mismatch")

for key in scene_ids:
    scene = drafts[key]
    assert scene["direct_sql"] is True
    assert {s["layer_id"] for s in scene["sources"]} == {s["layer_id"] for s in drafts["example-russian-topo"]["sources"]}
    buildings=layer(scene["nodes"],"buildings")["style"]["scene3d"]
    assert buildings["role"]=="building" and buildings["color"]!=[0,0,0]
    assert buildings["fixed_height_m"] is None
    assert layer(scene["nodes"],"forest")["style"]["scene3d"]["assets"]["asset"]=="forest_mix"
assert len({tuple(tuple(layer(drafts[key]["nodes"],id)["style"]["scene3d"]["color"]) for id in ("paper-background","water","forest","buildings","major-roads")) for key in scene_ids}) == len(scene_ids)
presets=request("/scene3d/gallery/presets.json")
assert {p["project_style"] for p in presets["items"]} >= scene_ids
assert all(not x["requires_imagery"] or not x["available"] for x in presets["items"])
assert {10,70,1000} <= {p["params"].get("gsd_cm") for p in presets["items"] if p["available"]}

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
    assert actual["title"] == draft["title"], (actual["title"], draft["title"])
    stored_layer = layer(actual["nodes"], first["id"])
    assert stored_layer is not None, first["id"]
    # Rust stores opacity as f32; JSON serialization can expose the binary32
    # representation. The expected user edit is 0.63, not a decimal bitstring.
    assert math.isclose(stored_layer["opacity"], 0.63, abs_tol=1e-6, rel_tol=0), stored_layer
    drafts[project_id] = actual
    for other in (ids | scene_ids) - {project_id}:
        assert active(other) == drafts[other], other
    path.write_text(json.dumps(drafts))
    print("Default seed exposed nine cartographic projects, sixteen synthetic scene projects and one verified Tegola project; edit in one did not change others")
elif mode in ("retained","retained-with-test-projects"):
    assert drafts == json.loads(path.read_text()), "Project settings changed during a server restart"
    print("All saved project settings were retained")
else:
    raise ValueError(mode)

