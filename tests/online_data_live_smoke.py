"""Actual public curated downloads through the native project HTTP API.

Uses only the production allowlist, validates the registered assets, renders
GeoJSON/GeoTIFF and checks the staged OSM extract without importing it. No
operator credentials, no database changes, no mock or arbitrary URL override.
"""
import contextlib
import hashlib
import io
import json
import os
import pathlib
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from PIL import Image

BINARY = pathlib.Path(sys.argv[1]).resolve()
PROJECT = '/api/projects/online-fixture'
ENDPOINT = PROJECT + '/assets/online'


def call(base, path, body=None, method=None):
    req = urllib.request.Request(base + path, method=method,
        data=None if body is None else json.dumps(body).encode(),
        headers={'Content-Type': 'application/json'})
    try:
        response = urllib.request.urlopen(req, timeout=60)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        return response.status, response.read()


def json_ok(base, path, body=None, method=None):
    code, raw = call(base, path, body, method)
    assert code == 200, (path, code, raw[:400])
    return json.loads(raw)


@contextlib.contextmanager
def renderer(root):
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    base = f'http://127.0.0.1:{port}'
    env = {k: v for k, v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_CONFIG=str(root/'config.json'), MAP_RENDERER='cpu',
        MAP_BIND=f'127.0.0.1:{port}', MAP_PROJECTS_DIR=str(root/'projects'),
        MAP_ONLINE_DATA_RESERVE_MIB='128', MAP_DISK_TILE_CACHE_MODE='off')
    with (root/'server.log').open('a') as log:
        process = subprocess.Popen([str(BINARY)], cwd=root, env=env, stdout=log, stderr=log)
        try:
            for _ in range(150):
                assert process.poll() is None, 'renderer exited'
                try:
                    if json_ok(base, '/healthz')['status'] == 'ok':
                        break
                except OSError:
                    pass
                time.sleep(.15)
            else:
                raise AssertionError('renderer readiness')
            yield base
        except BaseException:
            print((root/'server.log').read_text()[-8000:], file=sys.stderr)
            raise
        finally:
            process.terminate()
            try:
                process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                process.kill(); process.wait()


def download(base, dataset):
    job = json_ok(base, ENDPOINT, {'dataset_id': dataset}, 'POST')
    deadline = time.monotonic() + 180
    while time.monotonic() < deadline:
        job = json_ok(base, ENDPOINT + '/' + job['id'])
        if job['state'] not in ('running', 'publishing'):
            break
        time.sleep(.5)
    assert job['state'] == 'complete', job
    result = job['result']
    assert result['dataset']['id'] == dataset and result['checksum_verified'] is True, result
    assert len(result['sha256']) == 64
    print('ONLINE_DOWNLOAD_PASS', dataset, result['sha256'], flush=True)
    return result


def render(base, layer):
    code, png = call(base, PROJECT + f'/composite/2/2/1.png?layers={layer}&renderer=cpu')
    assert code == 200 and png.startswith(b'\x89PNG'), (layer, code, png[:150])
    image = Image.open(io.BytesIO(png)).convert('RGBA')
    assert image.size == (256, 256) and image.getchannel('A').getbbox(), layer
    return image.tobytes()


with tempfile.TemporaryDirectory() as work:
    root = pathlib.Path(work)
    (root/'config.json').write_text(json.dumps({'renderer': 'cpu', 'layers': [], 'view': {'lat': 0, 'lon': 0, 'zoom': 2}}))
    with renderer(root) as base:
        json_ok(base, PROJECT, {'title': 'Online fixture', 'clone_configured': False}, 'POST')
        catalog = json_ok(base, ENDPOINT)
        datasets = {x['id']: x for x in catalog['datasets']}
        assert datasets['earth-coastline']['kind'] == 'geojson'
        assert datasets['earth-shaded-relief']['kind'] == 'raster_zip'
        assert datasets['osm-monaco']['kind'] == 'osm_pbf'
        assert call(base, ENDPOINT, {'dataset_id': 'http://127.0.0.1:8080'}, 'POST')[0] == 400
        coast = download(base, 'earth-coastline')['receipt']['asset']
        relief = download(base, 'earth-shaded-relief')['receipt']['asset']
        assert coast['path'].endswith('.geojson') and relief['path'].endswith('.tif')
        draft = {'title': 'Online fixture', 'sources': [
            {'kind': 'asset', 'id': 'coast', 'path': coast['path']},
            {'kind': 'asset', 'id': 'relief', 'path': relief['path']}], 'nodes': [
            {'kind': 'layer', 'id': 'coast', 'title': 'Coastline', 'source_id': 'coast', 'style': {'stroke': [0.1, 0.3, 0.8, 1], 'width': 2, 'generalize': False}},
            {'kind': 'layer', 'id': 'relief', 'title': 'Relief', 'source_id': 'relief', 'style': {}}]}
        saved = json_ok(base, PROJECT, draft, 'PUT')
        assert saved['applied']
        expected = {name: render(base, name) for name in ('coast', 'relief')}
        pbf = download(base, 'osm-monaco')
        receipt = pbf['receipt']
        assert receipt['kind'] == 'osm_pbf'
        path = root/'projects'/receipt['path']
        assert path.stat().st_size == receipt['size_bytes'] and hashlib.sha256(path.read_bytes()).hexdigest() == pbf['sha256']
        assert json_ok(base, PROJECT)['revision'] == saved['revision'], 'download changed project configuration'
    with renderer(root) as base:
        assert json_ok(base, PROJECT)['revision'] == saved['revision']
        assert {name: render(base, name) for name in expected} == expected
        stages = json_ok(base, ENDPOINT)['staged']
        assert any(x['path'] == receipt['path'] and x['sha256'] == pbf['sha256'] for x in stages), stages
    print('ONLINE_CATALOG_NATIVE_PASS: verified source downloads, vector/raster rendering, staged PBF and restart', flush=True)
