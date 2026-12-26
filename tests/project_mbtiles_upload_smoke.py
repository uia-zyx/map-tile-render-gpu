"""Actual isolated native raster MBTiles upload, TMS orientation, composition."""
import contextlib
import io
import json
import os
import pathlib
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from PIL import Image

def create_archive(path, fmt='png', mode='good'):
    with sqlite3.connect(path) as db:
        db.executescript('CREATE TABLE metadata(name TEXT,value TEXT);CREATE TABLE tiles(zoom_level INTEGER,tile_column INTEGER,tile_row INTEGER,tile_data BLOB);')
        db.executemany('INSERT INTO metadata VALUES(?,?)',[('name','colors'),('format',fmt)])
        if mode=='bad_view':
            db.execute('CREATE VIEW forbidden AS SELECT * FROM tiles')
        for x,row,color in [(0,1,(255,0,0)),(0,0,(0,0,255)),(1,0,(0,255,0))]:
            b=io.BytesIO()
            Image.new('RGB',(512,512) if mode=='size' else (256,256),color).save(b,'JPEG' if fmt=='jpg' else 'PNG')
            db.execute('INSERT INTO tiles VALUES(?,?,?,?)',(1,x,row,b.getvalue()))
        if mode=='duplicate':
            db.execute('INSERT INTO tiles SELECT * FROM tiles LIMIT 1')
        if mode=='xyz':
            db.execute("INSERT INTO metadata VALUES('scheme','xyz')")
        if mode=='coord':
            db.execute('UPDATE tiles SET tile_row=2')
        if mode=='corrupt':
            db.execute("UPDATE tiles SET tile_data=x'89504e470d0a1a0a'")
    return path.read_bytes()

if len(sys.argv)>1 and sys.argv[1]=='--fixture':
    create_archive(pathlib.Path(sys.argv[2]))
    sys.exit(0)
binary=pathlib.Path(sys.argv[1]).resolve()

def call(base, path, method='GET', body=None, raw=None):
    req=urllib.request.Request(base+path,method=method,
        data=raw if raw is not None else json.dumps(body).encode() if body is not None else None,
        headers={'Content-Type':'application/octet-stream' if raw is not None else 'application/json'})
    try:
        with urllib.request.urlopen(req,timeout=60) as f:return f.status,f.read()
    except urllib.error.HTTPError as e:return e.code,e.read()

def ok(base,path,method='GET',body=None,raw=None):
    st,data=call(base,path,method,body,raw)
    assert st==200,(path,st,data[:400])
    return data

@contextlib.contextmanager
def renderer(root):
    with socket.socket() as sock:
        sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    url=f'http://127.0.0.1:{port}'
    env=dict(os.environ,MAP_BIND=f'127.0.0.1:{port}',MAP_CONFIG=str(root/'config.json'),
        MAP_RENDERER='cpu',MAP_AI_ENABLE='0',MAP_PROJECTS_DIR=str(root/'projects'))
    log=(root/'renderer.log').open('a')
    proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
    try:
        for _ in range(120):
            try:
                if call(url,'/healthz')[0]==200:break
            except OSError:pass
            time.sleep(.1)
        else:raise AssertionError('renderer readiness')
        yield url
    finally:
        proc.terminate()
        try:proc.wait(timeout=5)
        except subprocess.TimeoutExpired:proc.kill();proc.wait()
        log.close()

def image(data):return Image.open(io.BytesIO(data)).convert('RGBA')
def at(data):return image(data).getpixel((128,128))
with tempfile.TemporaryDirectory() as work:
    root=pathlib.Path(work)
    (root/'projects').mkdir();(root/'base.geojson').write_text('{"type":"Point","coordinates":[0,0]}')
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[{'id':'base','title':'base','kind':'geojson','path':'base.geojson'}]}))
    png=create_archive(root/'valid.mbtiles')
    jpg=create_archive(root/'jpeg.mbtiles','jpg')
    invalid=[b'not sqlite',png[:100],create_archive(root/'pbf.mbtiles','pbf')]
    invalid += [create_archive(root/(m+'.mbtiles'),mode=m) for m in ['bad_view','duplicate','xyz','coord','corrupt','size']]
    with renderer(root) as b:
        for project in ('alpha','beta'):
            ok(b,'/api/projects/'+project,'POST',{'title':project,'clone_configured':False})
        prefix='/api/projects/alpha'
        endpoint=prefix+'/assets/import?name=map.mbtiles'
        for data in invalid:
            status,out=call(b,endpoint,'POST',raw=data)
            assert status==400,(status,out[:200])
        assert call(b,endpoint+'&layer=foo','POST',raw=png)[0]==400
        assert call(b,endpoint,'POST',raw=b'x'*(32*1024*1024+1))[0]==413
        assert json.loads(ok(b,prefix+'/assets'))['assets']==[]
        raster=json.loads(ok(b,endpoint,'POST',raw=png))
        meta=raster['metadata']
        assert meta['kind']=='raster_tiles' and meta['tile_count']==3 and meta['min_zoom']==meta['max_zoom']==1 and meta['format']=='png'
        assert raster['path'].endswith('.mbtiles')
        again=json.loads(ok(b,endpoint,'POST',raw=png))
        assert not again['created'] and again['path']==raster['path'],again
        raster_jpg=json.loads(ok(b,prefix+'/assets/import?name=map-jpg.mbtiles','POST',raw=jpg))
        assert raster_jpg['metadata']['format']=='jpg'
        point=json.loads(ok(b,prefix+'/assets/import?name=marker.geojson','POST',raw=b'{"type":"Point","coordinates":[-90,66.51326044311186]}'))
        assert json.loads(ok(b,'/api/projects/beta/assets'))['assets']==[]
        draft={'title':'Archive layers','sources':[
            {'kind':'asset','id':'r','path':raster['path']},
            {'kind':'asset','id':'j','path':raster_jpg['path']},
            {'kind':'asset','id':'v','path':point['path']}],
            'nodes':[{'kind':'layer','id':'r','title':'Raster tiles','source_id':'r','style':{}},
                     {'kind':'layer','id':'j','title':'JPEG archive','source_id':'j','style':{}},
                     {'kind':'layer','id':'v','title':'Marker','source_id':'v','style':{'point':[1,1,1,1],'radius':6}}]}
        assert call(b,'/api/projects/beta','PUT',draft)[0]==400
        ok(b,prefix,'PUT',draft)
        def tile(x,y,layers='r'):
            return ok(b,prefix+f'/composite/1/{x}/{y}.png?layers={layers}&renderer=cpu')
        assert at(tile(0,0))==(255,0,0,255)
        assert at(tile(0,1))==(0,0,255,255)
        assert at(tile(1,0))[3]==0
        assert at(tile(1,1))==(0,255,0,255)
        assert at(tile(0,0,'j'))[0]>=250 and at(tile(0,0,'j'))[3]==255
        before=tile(0,0,'r,v')
        assert at(before)==(255,255,255,255) and image(before).getpixel((30,30))==(255,0,0,255)
        R=20037508.342789244
        q=urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',
            BBOX=f'{-R},0,0,{R}',WIDTH=256,HEIGHT=256,LAYERS='r,v',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu'))
        assert image(ok(b,prefix+'/wms?'+q)).tobytes()==image(before).tobytes()
    with renderer(root) as b:
        assert ok(b,prefix+'/composite/1/0/0.png?layers=r,v&renderer=cpu')==before
    print('Actual isolated raster MBTiles upload PNG/JPEG, malformed input, TMS Y, transparent gaps, native styled composition, WMS and restart: PASS')
