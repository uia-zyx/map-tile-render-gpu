"""Native resolver regression with synthetic committed provenance, no live database.
The PBF is a tiny valid OSM fixture; matching provenance is not proof of DB liveness.
"""
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
from urllib.error import HTTPError
from urllib.parse import urlencode
from urllib.request import Request, urlopen

from shared_store_upload_http_smoke import tiny_pbf


def run(binary, root):
    g = '0123456789abcdef'
    store = root / 'store' / 'vector'
    store.mkdir(parents=True)
    generations = root / 'generations'
    folder = generations / g
    folder.mkdir(parents=True)
    raw = tiny_pbf()
    digest = hashlib.sha256(raw).hexdigest()
    (store / 'match.osm.pbf').write_bytes(raw)
    (store / 'wrong.osm.pbf').write_bytes(bytes([raw[0] ^ 1]) + raw[1:])
    snapshot = {'sha256': digest, 'pbf_bytes': len(raw)}
    source = {'source_id': 'regional', 'timestamp_basis': 'PBF replication header',
              'import_method': 'Osmium Tool 1.18.0 / PostGIS (thematic physical partitions)', **snapshot}
    source_path = folder / 'source.json'
    source_path.write_text(json.dumps(source))
    sha_path = folder / 'source.sha256'
    sha_path.write_text(digest + '\n')
    pointer = generations / 'active'
    pointer.write_text(g + '\n')
    schema = 'map_region_' + g
    tables = [{'id': id_, 'schema': schema, 'table': 'planet_osm_' + geom, 'geometry_column': 'way'}
              for id_, geom in [('areas', 'polygon'), ('lines', 'line'), ('points', 'point')]]
    artifacts = {p.name: {'sha256': hashlib.sha256(p.read_bytes()).hexdigest(), 'bytes': p.stat().st_size}
                 for p in (source_path, sha_path)}
    manifest = {'generation': g, 'render_mode': 'direct', 'storage': 'postgis',
                'snapshot': snapshot, 'inputs': [snapshot], 'settings': {'import_profile': 'osmium'},
                'osmium': {'tool_version': '1.18.0'}, 'artifacts': artifacts,
                'inventory': {'relations': [[schema, t['table'], 'p'] for t in tables]}}
    manifest_path = folder / 'manifest.json'
    manifest_path.write_text(json.dumps(manifest))
    config = root / 'config.json'
    config.write_text(json.dumps({'renderer': 'cpu', 'catalog': {
        'sources': [{'id': 'regional', 'title': 'Fixture', 'dsn_env': 'MAP_REGION_DSN', 'tables': tables}],
        'trees': [{'source_id': 'regional', 'table_id': t['id'], 'nodes': [{'kind': 'layer', 'layer_id': t['id']}]} for t in tables]},
        'layers': [{'id': t['id'], 'title': t['id'], 'kind': 'postgis'} for t in tables]}))
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0)); port = sock.getsockname()[1]
    base = f'http://127.0.0.1:{port}'
    env = {k: v for k, v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_CONFIG=str(config), MAP_SHARED_STORE_ROOT=str(store.parent), MAP_PROJECTS_DIR=str(root/'projects'),
               MAP_POSTGIS_FINAL_STATIC_GENERATION=g, MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),
               MAP_SHEET_SOURCE_PROVENANCE=str(source_path), MAP_SHEET_PROVENANCE_SHA256=digest,
               MAP_REGION_DSN='host=127.0.0.1 port=65534 dbname=fixture user=region_reader sslmode=disable',
               MAP_RENDERER='cpu', MAP_EXAMPLE_SEED_PRESETS='0', MAP_TEGOLA_EXAMPLE_BOOTSTRAP='0',
               MAP_TEGOLA_ACTIVATION='0', MAP_DISK_TILE_CACHE_MODE='off', MAP_AI_ENABLE='0',
               MAP_BIND=f'127.0.0.1:{port}', MAP_LOG_LEVEL='error')

    def get(path, status=200, method='GET', headers=None):
        request = Request(base+path, method=method, headers=headers or {})
        try:
            with urlopen(request, timeout=20) as r:
                assert r.status == status, (path, r.status, status)
                return json.load(r), r.headers
        except HTTPError as e:
            assert e.code == status, (path, e.code, e.read())
            return None, e.headers

    def resolve(name, *args, **kwargs):
        return get('/api/store/pbf/resolve?' + urlencode({'path': 'store:vector/'+name}), *args, **kwargs)

    log = root / 'server.log'
    with log.open('wb') as output:
        p = subprocess.Popen([str(binary)], cwd=root, env=env, stdout=output, stderr=output)
        try:
            for _ in range(120):
                assert p.poll() is None, 'server exited'
                try:
                    if get('/healthz')[0]['status'] == 'ok': break
                except OSError: pass
                time.sleep(.25)
            else: raise AssertionError('server not ready')
            result, headers = resolve('match.osm.pbf', headers={'Sec-Fetch-Site': 'same-origin'})
            assert headers.get('Cache-Control') == 'no-store'
            prepared = result['prepared']
            assert prepared['generation'] == g and prepared['match_kind'] == 'snapshot', result
            assert {t['table_id'] for t in prepared['tables']} == {'areas', 'lines', 'points'}, result
            assert resolve('wrong.osm.pbf')[0]['prepared'] is None
            resolve('../foo.pbf', 400)
            resolve('match.osm.pbf', 403, headers={'Sec-Fetch-Site': 'cross-site'})
            resolve('match.osm.pbf', 405, method='HEAD')
            pointer.write_text('aaaaaaaaaaaaaaaa\n')
            assert resolve('match.osm.pbf')[0]['prepared'] is None
            pointer.write_text(g+'\n')
            manifest['artifacts']['source.json']['sha256'] = '0'*64
            manifest_path.write_text(json.dumps(manifest))
            assert resolve('match.osm.pbf')[0]['prepared'] is None
            print('Native shared PBF HTTP regression PASS: digest, catalog, origin, stale generation and ledger')
        except BaseException:
            print(log.read_text(errors='replace')[-6000:]); raise
        finally:
            p.terminate(); p.wait(timeout=10)


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='shared-pbf-http-') as d:
        run(Path(sys.argv[1]).resolve(), Path(d).resolve())
