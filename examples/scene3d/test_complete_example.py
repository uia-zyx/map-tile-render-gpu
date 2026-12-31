"""Offline developer checks; mock HTTP is not a native render or gallery deliverable."""
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import unittest
from argparse import Namespace
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer

from PIL import Image
from osgeo import gdal,osr
from docker_launch import docker_plan
from fixture_assets import engine_assets
from imagery_source import inspect_imagery
from regional_sources import sha

HERE=Path(__file__).resolve().parent

class ExampleContract(unittest.TestCase):
 def test_shipped_asset_checksums(self):
    info=engine_assets(HERE)
    self.assertGreaterEqual(len(info['texture_sets']),3);self.assertGreaterEqual(len(info['models']),11)
    self.assertTrue(info['no_runtime_download']);self.assertGreater(info['verified_runtime_bytes'],0)

 def test_imagery_spatial_gate(self):
    with tempfile.TemporaryDirectory() as d:
        p=Path(d)/'operator-image.tif';srs=osr.SpatialReference();srs.ImportFromEPSG(4326)
        ds=gdal.GetDriverByName('GTiff').Create(str(p),16,16,3,gdal.GDT_Byte);ds.SetProjection(srs.ExportToWkt());ds.SetGeoTransform((7.42,.00001,0,43.74,0,-.00001));ds=None
        info=inspect_imagery(p,[7.419,43.73,7.437,43.746]);self.assertEqual(info['dimensions'],[16,16]);self.assertTrue(info['footprint_only_not_valid_pixel_coverage']);self.assertLess(info['selected_footprint_coverage_fraction'],1)
        with self.assertRaises(ValueError):inspect_imagery(p,[30,30,31,31])

 def test_docker_plan(self):
    with tempfile.TemporaryDirectory() as d:
        source=Path(d)/'region.osm.pbf';source.write_bytes(b'local explicit path only')
        a=Namespace(compose_project='test-scene',backend='gpu',gpu_vendor='nvidia',nvidia_auto=False,port=8087,cache='read-write',pbf=source,dem=None,dem_dir=None,imagery=None,pbf_url=None,pbf_sha256=None,imagery_attribution=None,imagery_kind=None,bbox=[1,2,3,4],sea_seed=None,vehicles_per_km=5,vehicle_seed=1,skip_build=False,gallery=True,gallery_span=2,gallery_zoom=19,gallery_lon=7.43,gallery_lat=43.74,gallery_variants='13-mono',gallery_allow_partial_imagery=False,gallery_include_raytrace=False,project_style='scene-natural')
        cmd,steps,env,gallery=docker_plan(a,HERE)
        self.assertIn(str(HERE/'compose.nvidia.yml'),cmd);self.assertEqual(sum('build' in s for s in steps),1)
        prep=next(s for s in steps if 'prepare' in s);self.assertIn(f'{source}:/operator-input/region.osm.pbf:ro',prep);self.assertIn('--accept-dem-license',prep);self.assertIn('/operator-input/region.osm.pbf',prep)
        self.assertNotIn('down',sum(steps,[]));self.assertIn('--imagery-layer',gallery);self.assertIn('13-mono',gallery);self.assertEqual(gallery[gallery.index('--lon')+1],'7.43');self.assertEqual(gallery[gallery.index('--lat')+1],'43.74')
        a.backend='auto';a.nvidia_auto=True;cmd,_,_,_=docker_plan(a,HERE);self.assertIn(str(HERE/'compose.nvidia-auto.yml'),cmd)

 def test_catalog_multiple_cameras_and_hybrid_gate_mock(self):
    # Deliberately fake API responses to exercise catalog bookkeeping only.
    raw=io.BytesIO();Image.new('RGBA',(256,256),(20,30,40,255)).save(raw,format='PNG');payload=raw.getvalue()
    class Handler(BaseHTTPRequestHandler):
        def log_message(self,*args):pass
        def do_GET(self):
            if self.path.startswith('/tiles3d/capabilities'):
                self.send_response(200);self.send_header('Content-Type','application/json');self.end_headers();self.wfile.write(json.dumps({'enabled':True,'renderer':'cpu-reference','version':12,'sensor':{'synthetic':True,'modes':['none','mono','pan']}}).encode());return
            self.send_response(200);self.send_header('Content-Type','image/png');self.send_header('X-Map-3D-Terrain','dem');self.send_header('X-Map-3D-Terrain-Surface','dsm');self.send_header('X-Map-3D-Terrain-Grounding','approximate-dsm');self.send_header('X-Map-3D-Backend','cpu-reference');self.send_header('X-Map-Imagery','synthetic-scene-not-satellite');self.end_headers();self.wfile.write(payload)
    server=ThreadingHTTPServer(('127.0.0.1',0),Handler);threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
      with tempfile.TemporaryDirectory() as d:
        root=Path(d);manifest=root/'manifest.json';manifest.write_text(json.dumps({'bbox':[7.4,43.7,7.5,43.8],'source':{'osm':{'sha256':'a'*64}},'camera':{'lon':7.43,'lat':43.74,'zoom':18},'terrain_grounding':{'surface_kind':'dsm','grounding_mode':'approximate-dsm'},'files':{'config.json':{'sha256':'b'*64},'data/dem-native.tif':{'sha256':'c'*64}}}))
        args=[sys.executable,str(HERE/'gallery.py'),f'http://127.0.0.1:{server.server_port}',str(root/'gallery'),'--manifest',str(manifest),'--zoom','18','--variants','13-mono']
        subprocess.run(args,check=True,capture_output=True,text=True);subprocess.run(args+['--lon','7.44'],check=True,capture_output=True,text=True)
        cat=json.loads((root/'gallery'/'catalog.json').read_text(encoding='utf-8'));variants=[i for i in cat['items'] if i.get('variant')=='13-mono'];self.assertEqual(len(variants),2);self.assertEqual(len({i['file'] for i in variants}),2)
        for item in cat['items']:
            self.assertEqual(item['sha256'],sha(root/'gallery'/item['file']));self.assertEqual(item['params']['zoom'],18)
        self.assertTrue(any(i['params'].get('comparison') for i in cat['items']))
        self.assertTrue(all(i.get('terrain_grounding')=='approximate-dsm' for i in variants))
    finally:server.shutdown();server.server_close()

if __name__=='__main__':unittest.main()
