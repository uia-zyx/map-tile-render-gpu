"""Exercise actual embedded library independently of HTTP SDK tests."""
import json
import os
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from rustmap_studio import NativeRenderer, NativeError

fixture = json.loads((Path(__file__).parent / "fixture.json").read_text())
prefix = sys.argv[1]
def populate(renderer):
    return [{"scene": renderer.load_geojson(layer["geojson"]), **{k:v for k,v in layer.items() if k != "geojson"}} for layer in fixture["layers"]]

def bad(call):
    try:
        call()
    except NativeError as exc:
        assert str(exc)
    else:
        raise AssertionError("Native call should fail")

with NativeRenderer() as a, NativeRenderer() as b:
    layers = populate(a)
    png = a.render_png(0,0,0,layers)
    rgba = a.render_rgba(0,0,0,layers)
    assert len(rgba) == 256*256*4 and png[:8] == b"\x89PNG\r\n\x1a\n"
    assert a.render_png(0,0,0,layers) == png
    bad(lambda: b.render_png(0,0,0,layers)) # scene ownership
    bad(lambda: a.load_geojson("invalid"))
    bad(lambda: a.render_png(23,0,0,layers))
    bad(lambda: a.render_png(0,0,0,[{"scene":layers[0]["scene"],"style":{"radius":-1}}]))
    bad(lambda: a.render_png(0,0,0,[]))
    layers_b = populate(b)
    with ThreadPoolExecutor(max_workers=4) as pool:
        results = list(pool.map(lambda i: (a if i%2==0 else b).render_png(0,0,0,layers if i%2==0 else layers_b),range(12)))
    assert all(r == png for r in results)
    a.unload(layers[0]["scene"])
    bad(lambda: a.render_png(0,0,0,layers))
    bad(lambda: a.unload(layers[0]["scene"]))
    # File source loading is local, with a bounded read.
    with tempfile.TemporaryDirectory() as temp:
        path = Path(temp)/"scene.geojson"
        path.write_text(json.dumps(fixture["layers"][0]["geojson"]))
        scene = a.load_file(path)
        a.unload(scene)
bad(lambda: a.render_png(0,0,0,layers))
# Driver failure must not silently switch to CPU. This is a conservative
# configuration-error witness, not physical GPU verification.
old = os.environ.get("MAP_GPU_VENDOR")
try:
    os.environ["MAP_GPU_VENDOR"] = "invalid"
    bad(lambda: NativeRenderer("wgpu"))
    bad(lambda: NativeRenderer("cuda"))
finally:
    if old is None:
        os.environ.pop("MAP_GPU_VENDOR",None)
    else:
        os.environ["MAP_GPU_VENDOR"] = old
Path(prefix+".png").write_bytes(png)
Path(prefix+".rgba").write_bytes(rgba)
print("PYTHON_NATIVE_SDK_OK")

# Optional mixed local raster + vector example, used by feature-specific CI.
raster_path = os.environ.get("RUSTMAP_RASTER_FIXTURE")
if raster_path:
    with NativeRenderer() as local:
        raster = local.load_raster_file(raster_path)
        scene = local.load_geojson({"type":"Point","coordinates":[37.62,54.19]})
        layers=[{"scene":raster,"opacity":0.9},{"scene":scene,"style":{"point":[1,0,0,1],"radius":8}}]
        p=local.render_png(12,2476,1311,layers)
        r=local.render_rgba(12,2476,1311,layers)
        bad(lambda: local.render_png(12,2476,1311,[{"scene":raster,"style":{"radius":1}}]))
        bad(lambda: local.load_raster_file(raster_path+".missing"))
        local.unload(raster)
        bad(lambda: local.render_png(12,2476,1311,layers))
        Path(prefix+".raster.png").write_bytes(p)
        Path(prefix+".raster.rgba").write_bytes(r)
    print("PYTHON_NATIVE_GDAL_HYBRID_OK")
