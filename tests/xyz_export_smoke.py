#!/usr/bin/env python3
"""Actual HTTP export smoke test (standard library only)."""
import argparse
import io
import json
import math
import urllib.error
import urllib.parse
import urllib.request
import zipfile

ORIGIN = 20037508.342789244

def request(url, payload=None, form=False):
    if payload is None:
        req = urllib.request.Request(url)
    elif form:
        data = urllib.parse.urlencode({"request": json.dumps(payload)}).encode()
        req = urllib.request.Request(url, data=data, headers={"Content-Type": "application/x-www-form-urlencoded"})
    else:
        req = urllib.request.Request(url, data=json.dumps(payload).encode(),
                                     headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=90) as response:
        return response.status, response.headers, response.read()

def expect_bad(base, payload):
    try:
        request(base + "/exports/xyz", payload)
    except urllib.error.HTTPError as error:
        assert error.code == 400, (error.code, error.read())
        return
    raise AssertionError(f"invalid export accepted: {payload}")

def verify_archive(body, expected, base, layers, z, trange, renderer):
    with zipfile.ZipFile(io.BytesIO(body)) as archive:
        assert archive.testzip() is None
        manifest = json.loads(archive.read("manifest.json"))
        assert manifest["complete"], manifest
        assert manifest["expected_tiles"] == manifest["written_tiles"] == expected
        assert manifest["failed_tiles"] == manifest["skipped_tiles"] == 0
        assert len(archive.namelist()) == expected + 1
        for layer in layers:
            for x in range(trange["x_min"], trange["x_max"] + 1):
                for y in range(trange["y_min"], trange["y_max"] + 1):
                    member = f'{layer["id"]}/{z}/{x}/{y}.png'
                    tile = archive.read(member)
                    assert tile.startswith(b"\x89PNG\r\n\x1a\n")
                    query = {"renderer": renderer}
                    if layer.get("style") is not None:
                        query["style"] = json.dumps(layer["style"])
                    _, _, direct = request(base + "/tiles/" + member + "?" + urllib.parse.urlencode(query))
                    assert tile == direct, f"ZIP PNG differs from direct render: {member}"
        return manifest

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("base", nargs="?", default="http://127.0.0.1:8080")
    args = parser.parse_args()
    base = args.base.rstrip("/")
    _, _, raw = request(base + "/exports/xyz/capabilities")
    caps = json.loads(raw)
    assert caps["format"] == "zip" and caps["max_tiles"] == 4096
    _, _, raw = request(base + "/healthz")
    view = json.loads(raw).get("view") or {"lat": 0, "lon": 0, "zoom": 2}
    _, _, raw = request(base + "/layers")
    catalogue = json.loads(raw)
    assert catalogue
    z = view["zoom"]
    n = 1 << z
    x = min(n - 1, max(0, math.floor((view["lon"] + 180) / 360 * n)))
    y = min(n - 1, max(0, math.floor((1 - math.asinh(math.tan(math.radians(view["lat"]))) / math.pi) / 2 * n)))
    chosen = [l for l in catalogue if l["min_zoom"] <= z <= l["max_zoom"]][:2]
    assert chosen
    layers = [{"id": layer["id"], "opacity": .75} for layer in chosen]
    if chosen[0].get("style"):
        override = dict(chosen[0]["style"], width=3, generalize=False)
        layers[0]["style"] = override
    trange = {"x_min": x, "x_max": min(n - 1, x + 1), "y_min": y, "y_max": y}
    expected = len(layers) * (trange["x_max"] - trange["x_min"] + 1)
    payload = {"zoom": z, "tile_range": trange, "layers": layers, "renderer": "cpu"}
    status, headers, body = request(base + "/exports/xyz", payload)
    assert status == 200 and headers.get_content_type() == "application/zip"
    assert "attachment" in headers["Content-Disposition"]
    manifest = verify_archive(body, expected, base, layers, z, trange, "cpu")
    assert manifest["layers"][0]["opacity"] == .75
    if layers[0].get("style"):
        assert manifest["layers"][0]["style"]["width"] == 3
        assert manifest["layers"][0]["style"]["generalize"] is False
    # Native browser form endpoint is the same export contract.
    _, _, form_body = request(base + "/exports/xyz/download", payload, form=True)
    verify_archive(form_body, expected, base, layers, z, trange, "cpu")
    expect_bad(base, dict(payload, layers=[{"id": "../escape"}]))
    expect_bad(base, dict(payload, layers=[layers[0], layers[0]]))
    expect_bad(base, dict(payload, tile_range=dict(trange, x_min=n, x_max=n)))
    expect_bad(base, dict(payload, bbox=[-ORIGIN, -ORIGIN, ORIGIN, ORIGIN]))
    # Any configured layer, with valid tile coordinates but overly broad range.
    sz = max(7, z)
    sn = 1 << sz
    expect_bad(base, dict(payload, zoom=sz, tile_range={"x_min":0,"x_max":sn-1,"y_min":0,"y_max":sn-1}))
    print(f"PASS: {expected} real PNGs in each ZIP; CRC, direct tile parity, style and form; invalid ranges rejected.")

if __name__ == "__main__":
    main()
