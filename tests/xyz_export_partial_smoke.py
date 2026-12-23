#!/usr/bin/env python3
"""Actual partial ZIP and disconnect smoke test. Usage: python script /path/to/binary."""
from pathlib import Path
import tempfile,subprocess,os,socket,time,json,urllib.request,urllib.error,io,zipfile,sys
binary=Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory() as tmp:
 root=Path(tmp);(root/'points.geojson').write_text('{"type":"FeatureCollection","features":[{"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[0,0]}}]}')
 (root/'broken.tif').write_bytes(b'Not a raster source')
 (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[{'id':'good','title':'Good','kind':'geojson','path':'points.geojson'},{'id':'bad','title':'Bad','kind':'raster','path':'broken.tif'}]}))
 with socket.socket() as sock: sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 env=dict(os.environ,MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_CONFIG=str(root/'config.json'))
 with (root/'server.log').open('wb') as log:
  process=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
  base=f'http://127.0.0.1:{port}'
  def export(payload):
   return urllib.request.urlopen(urllib.request.Request(base+'/exports/xyz',data=json.dumps(payload).encode(),headers={'Content-Type':'application/json'}),timeout=30)
  try:
   for _ in range(100):
    try:
     with urllib.request.urlopen(base+'/healthz',timeout=.5) as r: assert r.status==200
     break
    except OSError: time.sleep(.1)
   else: raise RuntimeError('server did not start')
   payload={'zoom':0,'tile_range':{'x_min':0,'x_max':0,'y_min':0,'y_max':0},'layers':[{'id':'good'},{'id':'bad'}],'renderer':'cpu'}
   with export(payload) as r: body=r.read()
   with zipfile.ZipFile(io.BytesIO(body)) as archive:
    assert archive.testzip() is None
    manifest=json.loads(archive.read('manifest.json'))
    assert manifest['complete'] is False,manifest
    assert manifest['expected_tiles']==2 and manifest['written_tiles']==1 and manifest['failed_tiles']==1,manifest
    assert set(archive.namelist())=={'good/0/0/0.png','manifest.json'}
    print('PASS partial ZIP valid, exact missing tile recorded',manifest['failure_details'])
   big={'zoom':6,'tile_range':{'x_min':0,'x_max':63,'y_min':0,'y_max':63},'layers':[{'id':'good'}],'renderer':'cpu'}
   response=export(big);assert response.read(64).startswith(b'PK');response.close()
   tiny=dict(payload,layers=[{'id':'good'}])
   for _ in range(60):
    try:
     with export(tiny) as r: body=r.read()
     with zipfile.ZipFile(io.BytesIO(body)) as archive: assert json.loads(archive.read('manifest.json'))['complete']
     print('PASS client disconnect releases export permit; subsequent ZIP complete')
     break
    except urllib.error.HTTPError as error:
     assert error.code==503,error.code
     time.sleep(.1)
   else: raise AssertionError('export permit stuck after client disconnect')
  finally:
   process.terminate()
   try: process.wait(5)
   except subprocess.TimeoutExpired: process.kill();process.wait()
   if process.returncode not in (0,-15): print((root/'server.log').read_text(errors='replace'))
