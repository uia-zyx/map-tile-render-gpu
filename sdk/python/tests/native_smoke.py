"""Opt-in real Studio SDK smoke. Use a disposable server/project storage.
The server must have local configured demo layers and revision history enabled.
"""
import argparse
import uuid
import math
from rustmap_studio import StudioClient, Tile, ApiError

def run(base_url: str):
    c=StudioClient(base_url)
    root=c.health()
    layers=c.layers()
    assert root and layers
    key="sdk-smoke-"+uuid.uuid4().hex[:12]
    project=c.create_project(key,"SDK integration fixture",clone_configured=True)
    assert project.revision
    # Repository's ordinary point demo, actual visible point coordinate.
    layer="points"
    assert any(l["id"]==layer for l in c.layers(key))
    z=14; lon=37.59159; lat=55.746408; n=1<<z
    tile=Tile(z,int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n))
    first=c.tile(layer,tile,project=key,renderer="cpu")
    assert first.data.startswith(b"\x89PNG") and not first.partial
    before=c.project(key)
    changed=c.set_layer_style(key,layer,{"radius":9})
    assert changed.revision!=before.revision
    try:
        c.save_project(key,before.active,expected_revision=before.revision)
    except ApiError as error:
        assert error.status==409,error.status
    else:
        raise AssertionError("Expected stale revision rejection")
    second=c.tile(layer,tile,project=key,renderer="cpu")
    assert second.data!=first.data and not second.partial
    combined=c.composite(tile,[layer],project=key,renderer="cpu")
    assert combined.data.startswith(b"\x89PNG") and not combined.partial
    print("Native SDK HTTP PASS: real project, style revision, stale 409, tile/composite PNG",key)

if __name__=="__main__":
    arg=argparse.ArgumentParser()
    arg.add_argument("base_url")
    run(arg.parse_args().base_url)
