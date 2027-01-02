"""Stream actual TIFF/COG and framed PBF through the native shared-store route.

Usage: python tests/shared_store_upload_http_smoke.py target/debug/map-tile-render-gpu
Optional --pbf /path/to/real.osm.pbf validates a real extract as well. A small
exact-module Axum harness can be tested using --harness (GeoJSON validator is
then deliberately excluded; native integration tests cover that separately).
All writes go to a fresh temporary store with actual disk reserve checks.
"""
import argparse
import contextlib
import hashlib
import http.client
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
import urllib.parse
import zlib


def varint(n):
    out = bytearray()
    while n >= 128:
        out.append((n & 127) | 128)
        n >>= 7
    out.append(n)
    return bytes(out)


def field(n, data):
    if isinstance(data, int):
        return varint(n << 3) + varint(data)
    return varint(n << 3 | 2) + varint(len(data)) + data


def block(kind, raw, compressed=False):
    blob = field(2, len(raw)) + field(3, zlib.compress(raw)) if compressed else field(1, raw)
    head = field(1, kind) + field(3, len(blob))
    return len(head).to_bytes(4, 'big') + head + blob


def tiny_pbf():
    # Valid OSM PBF root header; raw PrimitiveBlock contains a string table
    # with reserved empty entry, and one node with id 1 at 0°,0°.
    schema = field(4, b'OsmSchema-V0.6')
    node = field(1, 2) + field(8, 0) + field(9, 0)
    primitive = field(1, field(1, b'')) + field(2, field(1, node))
    return block(b'OSMHeader', schema, compressed=True) + block(b'OSMData', primitive)


def call(port, method='GET', name=None, data=None, chunked=False):
    c = http.client.HTTPConnection('127.0.0.1', port, timeout=100)
    path = '/api/store/files' + ('?' + urllib.parse.urlencode({'name': name}) if name is not None else '')
    try:
        headers = {'Content-Type': 'application/octet-stream'} if data is not None else {}
        if isinstance(data, Path):
            with data.open('rb') as f:
                if chunked:
                    c.request(method, path, body=iter(lambda: f.read(256 * 1024), b''), headers=headers, encode_chunked=True)
                else:
                    headers['Content-Length'] = str(data.stat().st_size)
                    c.request(method, path, body=f, headers=headers)
        else:
            c.request(method, path, body=data, headers=headers)
        r = c.getresponse(); payload = r.read()
        return r.status, json.loads(payload)
    finally:
        c.close()


def sha(path):
    h = hashlib.sha256()
    with path.open('rb') as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b''):
            h.update(chunk)
    return h.hexdigest()


def peak_rss(pid):
    try:
        return int(next(v.split()[1] for v in Path(f'/proc/{pid}/status').read_text().splitlines() if v.startswith('VmHWM:')))
    except (OSError, StopIteration):
        return None


@contextlib.contextmanager
def server(binary, root, harness=False):
    store = root / 'store'; store.mkdir()
    for sub in ('data', 'vector', 'raster', 'projects', 'cache'):
        (store / sub).mkdir()
    (root / 'point.geojson').write_text('{"type":"Point","coordinates":[0,0]}')
    (root / 'config.json').write_text(json.dumps({'renderer': 'cpu', 'layers':[{'id':'point','title':'Fixture','kind':'geojson','path':'point.geojson'}]}))
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0)); port = sock.getsockname()[1]
    env = {k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_SHARED_STORE_ROOT=str(store), MAP_SHARED_STORE_RESERVE_MIB='64', MAP_BIND=f'127.0.0.1:{port}', TEST_BIND=f'127.0.0.1:{port}', MAP_CONFIG=str(root/'config.json'), MAP_RENDERER='cpu', MAP_PROJECTS_DIR=str(store/'projects'), MAP_AI_ENABLE='0')
    log = root/'server.log'
    with log.open('wb') as out:
        p = subprocess.Popen([str(binary)], cwd=root, env=env, stdout=out, stderr=out)
        try:
            for _ in range(150):
                if p.poll() is not None:
                    raise RuntimeError('server exited')
                try:
                    if call(port)[0] == 200:
                        break
                except (OSError, http.client.HTTPException):
                    pass
                time.sleep(.1)
            else:
                raise RuntimeError('server readiness timeout')
            yield port, store, p.pid
        except BaseException:
            out.flush(); print(log.read_text(errors='replace')[-6000:]); raise
        finally:
            p.terminate()
            try: p.wait(timeout=10)
            except subprocess.TimeoutExpired: p.kill();p.wait()


def run(root, binary, real_pbf, harness):
    large = root/'large.tif'; small = root/'small.tif'; cog = root/'small-cog.tif'
    for path, dtype, w, h in ((large,'Float32',5000,4000),(small,'Int16',128,128)):
        subprocess.run(['gdal_create','-of','GTiff','-ot',dtype,'-outsize',str(w),str(h),'-burn','100','-a_nodata','-9999','-a_srs','EPSG:32632','-a_ullr','370000','4840000','375000','4836000','-co','TILED=YES',str(path)],check=True)
    subprocess.run(['gdal_translate','-q','-of','COG',str(small),str(cog)],check=True)
    assert large.stat().st_size > 64*1024*1024
    pbf = root/'tiny.osm.pbf';pbf.write_bytes(tiny_pbf())
    with server(binary,root,harness) as (port,store,pid):
        before=peak_rss(pid)
        def upload(path,name=None,chunked=False,kind='geotiff'):
            start=time.monotonic();status,item=call(port,'POST',name or path.name,path,chunked)
            assert status==200,(status,item)
            assert item['kind']==kind and item['ready']==(kind!='osm_pbf') and item['import_required']==(kind=='osm_pbf'),item
            assert item['path'].startswith('store:data/') and item['id']==item['path']
            actual=store/item['path'].removeprefix('store:')
            assert item['size_bytes']==path.stat().st_size==actual.stat().st_size
            assert item['sha256']==sha(path)==sha(actual)
            print('actual upload',path.name,path.stat().st_size,'bytes',round(time.monotonic()-start,3),'s',item['kind'],item['ready'])
            return item,actual
        item,path=upload(large,chunked=True)
        item2,actual2=upload(cog)
        mtime=actual2.stat().st_mtime_ns
        again,duplicate=upload(cog)
        assert again['created'] is False and duplicate==actual2 and duplicate.stat().st_mtime_ns==mtime
        _,pb=upload(pbf,kind='osm_pbf')
        if real_pbf:upload(real_pbf,kind='osm_pbf')
        if not harness:
            vector=root/'vector.geojson';vector.write_text('{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"Point","coordinates":[1,2]},"properties":{}}]}')
            upload(vector,kind='geojson')
            assert call(port,'POST','bad.geojson',b'{}')[0]==422
        baseline=sorted(p.name for p in (store/'data').iterdir())
        for name,bytes_,expected in [('wrong.tif',b'<VRTDataset/>',422),('bad.osm.pbf',tiny_pbf()[:-2],422),('fake.pbf',b'OSMHeader',422),('../escaped.tif',b'fake',422),('bad.exe',b'fake',415)]:
            status,diagnostic=call(port,'POST',name,bytes_);assert status==expected,(name,status,diagnostic)
        assert sorted(p.name for p in (store/'data').iterdir())==baseline
        # Insufficient host disk is refused using actual free bytes and declared
        # content length, without reading or preallocating that body.
        free=os.statvfs(store/'data'); impossible=free.f_bavail*free.f_frsize+1
        c=http.client.HTTPConnection('127.0.0.1',port,timeout=10)
        c.putrequest('POST','/api/store/files?name=no-space.tif');c.putheader('Content-Type','application/octet-stream');c.putheader('Content-Length',str(impossible));c.endheaders()
        response=c.getresponse();assert response.status==507,(response.status,response.read());c.close()
        # Incomplete streams have private names only; overlapping upload is
        # rejected and closing the socket cleans the temporary directory.
        s=socket.create_connection(('127.0.0.1',port),timeout=10)
        s.sendall(f'POST /api/store/files?name=interrupted.tif HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/octet-stream\r\nContent-Length: 10000000\r\n\r\n'.encode()+b'II*\0')
        for _ in range(100):
            if any(x.name.startswith('.upload-') for x in (store/'data').iterdir()):break
            time.sleep(.025)
        else: raise AssertionError('private stream staging not observed')
        assert call(port,'POST','other.pbf',tiny_pbf())[0]==429
        s.close()
        for _ in range(100):
            if not any(x.name.startswith('.upload-') for x in (store/'data').iterdir()):break
            time.sleep(.05)
        else: raise AssertionError('interrupted stream not cleaned')
        status,catalog=call(port);assert status==200
        assert sorted(f['name'] for f in catalog['files'])==baseline
        assert all(not f['ready'] for f in catalog['files'] if f['kind']=='osm_pbf')
        after=peak_rss(pid)
        print('server peak RSS KiB before/after',before,after,'; actual >64MiB chunked TIFF, immutable dedup, PBF pending, capacity/abort/concurrency/format guards PASS')


if __name__=='__main__':
    ap=argparse.ArgumentParser();ap.add_argument('binary',type=Path);ap.add_argument('--pbf',type=Path);ap.add_argument('--harness',action='store_true');ap.add_argument('--work-dir',type=Path,default=None);a=ap.parse_args()
    with tempfile.TemporaryDirectory(prefix='shared-upload-http-',dir=a.work_dir) as d:
        run(Path(d).resolve(),a.binary.resolve(),a.pbf.resolve() if a.pbf else None,a.harness)
