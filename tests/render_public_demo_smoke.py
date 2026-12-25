#!/usr/bin/env python3
"""Exercise the actual read-only Render demo image under its CI resource cap."""
import io
import json
import math
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from PIL import Image

base = sys.argv[1].rstrip('/')
host = sys.argv[2]
output = Path(sys.argv[3])
origin = 'https://' + host

def request(path, method='GET', payload=None, req_host=host, req_origin=None):
    headers = {'Host': req_host}
    data = None
    if payload is not None:
        data = json.dumps(payload).encode('utf-8')
        headers['Content-Type'] = 'application/json'
    if req_origin is not None:
        headers['Origin'] = req_origin
        headers['Sec-Fetch-Site'] = 'same-origin'
    req = urllib.request.Request(base + path, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=120) as response:
            return response.status, response.headers, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.headers, error.read()

def ok(path, **kwargs):
    status, headers, body = request(path, **kwargs)
    assert status == 200, (path, status, body[:500])
    return headers, body

def info(path):
    return json.loads(ok(path)[1])

def forbidden(path, method='GET', payload=None, req_host=host, req_origin=None):
    status, headers, body = request(path, method, payload, req_host, req_origin)
    assert status == 403, (path, status, body[:400])
    assert headers.get('Cache-Control') == 'no-store', (path, headers)

health = info('/healthz')
assert health['status'] == 'ok' and health['public_viewer'] is True
assert health['backend'] == 'cpu' and not health['hardware_confirmed'] and not health['gpu_available']
assert 'OpenStreetMap' in health['attribution'] and 'Copernicus' in health['attribution']
assert health['style_features']['pattern'] and health['style_features']['point_asset']
# Real preset uses a bundled forest symbol. The installed library is read-only.
symbols = info('/builtin-symbols')['symbols']
assert symbols and any(symbol['id'] == 'forest-tree' for symbol in symbols)
asset_headers, asset_png = ok('/patterns/' + symbols[0]['asset_id'])
assert asset_headers['Content-Type'].startswith('image/png') and asset_png.startswith(b'\x89PNG\r\n\x1a\n')
assert not health['style_features']['vector_mvt']
assert info('/api/projects')['enabled'] is False
ai = info('/ai/style/status')
assert ai['enabled'] is False and ai['feature_compiled'] is False

# Actual production React HTML, its built JS and the in-app documentation.
_, html = ok('/studio')
assert b'id="root"' in html
script = re.search(rb'<script[^>]+src="(/assets/[^"]+\.js)"', html)
assert script, html[:500]
headers, js = ok(script.group(1).decode())
assert 'javascript' in headers['Content-Type'] and len(js) > 1000
_, docs = ok('/docs')
assert b'guide-search' in docs and b'guide-card' in docs

# Confirm real, nontrivial native composed XYZ from the saved Monaco style.
layers = info('/layers')
visible = [layer['id'] for layer in layers if layer.get('visible') and layer.get('opacity', 1) > 0]
assert 1 <= len(visible) <= 32 and 'paper-background' in visible and 'hillshade-light' in visible
view = health['view']
z = view['zoom']
assert 7.3 < view['lon'] < 7.6 and 43.6 < view['lat'] < 43.9
n = 2 ** z
x = int((view['lon'] + 180) / 360 * n)
y = int((1 - math.asinh(math.tan(math.radians(view['lat']))) / math.pi) / 2 * n)
tile = f'/composite/{z}/{x}/{y}.png'
url = tile + '?' + urllib.parse.urlencode({'layers': ','.join(visible), 'renderer': 'cpu'})
start = time.monotonic()
headers, png = ok(url)
cold = time.monotonic() - start
assert headers['Content-Type'].startswith('image/png') and headers['X-Map-Cache'] == 'MISS'
image = Image.open(io.BytesIO(png)).convert('RGBA')
assert image.size == (256, 256)
pixels = list(image.getdata())
assert len(set(pixels)) > 10 and any(pixel[3] > 0 and pixel[:3] != (255, 255, 255) for pixel in pixels)
start = time.monotonic()
headers, warm = ok(url)
warm_seconds = time.monotonic() - start
assert headers['X-Map-Cache'] == 'HIT' and warm == png
output.parent.mkdir(parents=True, exist_ok=True)
output.write_bytes(png)

# The browser's two shared-composite lanes and draft preview do not need a
# project database. POST with an explicit same-origin host must work; identical
# saved parameters use the very same PNG.
headers, post = ok(tile, method='POST', payload={'layers': [{'id': name} for name in visible], 'renderer': 'cpu'}, req_origin=origin)
assert post == png and headers['X-Map-Cache'] == 'HIT'

# Correct public hostname in discovery, hostile host/origin rejected, no writes,
# no public WMS/ZIP batch work and no MVT/AI/terrain or asset upload.
tilejson = info('/tilejson/' + visible[0])
assert all(url.startswith(origin + '/') for url in tilejson['tiles'])
forbidden('/healthz', req_host='evil.example')
forbidden(tile, 'POST', {'layers': [{'id': visible[0]}]}, req_origin='https://evil.example')
for method, path in [
    ('POST', '/api/projects/public-test'),
    ('PUT', '/api/projects/public-test'),
    ('POST', '/api/projects/public-test/assets/import'),
    ('POST', '/patterns'),
    ('POST', '/exports/xyz'),
    ('POST', '/ai/settings'),
    ('POST', '/ai/project-style'),
    ('POST', '/terrain/derive'),
    ('GET', '/wms?SERVICE=WMS&REQUEST=GetCapabilities'),
    ('GET', '/mvt/buildings/14/1/1.pbf'),
]:
    forbidden(path, method, {} if method != 'GET' else None, req_origin=origin)
assert info('/api/projects')['enabled'] is False
print(f'PUBLIC DEMO NATIVE PASS: {len(visible)} layers, Monaco z{z}/{x}/{y} composed RGBA, cold {cold:.3f}s warm {warm_seconds:.3f}s, exact cache bytes, disabled writes, host/origin guard')
