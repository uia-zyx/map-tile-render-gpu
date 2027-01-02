"""Capability/response contract and mock HTTP regression for V17 gallery.
Mock PNGs are unit-test data only, not native screenshots or hardware proof.
"""
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import unittest
import urllib.parse
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from PIL import Image
from gallery_contract import capability_issue,validate_variant_response,summarize_relief,RAYTRACE_V15,RAYTRACE_VOLUME_GEOMETRY
from scene_catalog import catalog
from regional_sources import sha

HERE=Path(__file__).resolve().parent
ROWS={r['id']:r for r in catalog()['items']}
CAPS={'enabled':True,'renderer':'cpu-reference','version':17,'lighting':['day','night','dawn','sunset','bright'],'sensor':{'synthetic':True,'modes':['none','mono','pan','optical','pixel']},'weather':{'modes':['clear','cloudy','fog','rain','snow'],'seasons':['spring','summer','autumn','winter'],'cloud_types':['auto','cumulus','stratus','cirrus','cumulonimbus']},'raytrace':{'available':True,'height_parallax':True,'volume_atmosphere':RAYTRACE_VOLUME_GEOMETRY,'geometry_relief_cm':[0,30],'geometry_relief_zoom':[19,22]},'material_maps':{'geometry_relief_cm':[0,30],'geometry_relief_zoom':[19,22]}}

class GalleryV17(unittest.TestCase):
 def test_capability_gate_and_zoom(self):
    for id in ('60-cloud-cumulus','61-cloud-stratus','62-cloud-cirrus','63-cloud-cumulonimbus','64-ray-fog-shafts-day','65-ray-fog-shafts-dawn'):
        self.assertIsNone(capability_issue(ROWS[id],CAPS,18))
    self.assertIn('cloud type',capability_issue(ROWS['60-cloud-cumulus'],dict(CAPS,weather={'modes':['cloudy']}),18))
    self.assertIn('geometry sunlight visibility',capability_issue(ROWS['64-ray-fog-shafts-day'],dict(CAPS,raytrace={'available':True,'height_parallax':True,'volume_atmosphere':'hit_depth_cloud_fog_cpu'}),18))
    for id in ('66-roof-relief-reference','67-roof-relief-20','68-roof-relief-30','69-ray-roof-relief-20'):
        self.assertIn('zoom',capability_issue(ROWS[id],CAPS,18));self.assertIsNone(capability_issue(ROWS[id],CAPS,19))
    self.assertIn('unavailable',capability_issue(ROWS['69-ray-roof-relief-20'],dict(CAPS,raytrace={'available':True,'height_parallax':True}),19))

 def test_native_headers_proof(self):
    row=ROWS['60-cloud-cumulus'];h={'x-map-3d-backend':'cpu-reference','x-map-3d-cloud-type':'cumulus'};self.assertEqual(validate_variant_response(row,row['params'],h,18)['cloud_type'],'cumulus')
    with self.assertRaises(RuntimeError):validate_variant_response(row,row['params'],dict(h,**{'x-map-3d-cloud-type':'stratus'}),18)
    row=ROWS['64-ray-fog-shafts-day'];h={'x-map-3d-backend':'cpu-bvh-raytrace','x-map-3d-raytrace':RAYTRACE_V15};self.assertEqual(validate_variant_response(row,row['params'],h,18)['raytrace'],RAYTRACE_V15)
    with self.assertRaises(RuntimeError):validate_variant_response(row,row['params'],dict(h,**{'x-map-3d-raytrace':'cpu-bvh-primary-and-sun-shadows'}),18)
    row=ROWS['67-roof-relief-20'];headers={'x-map-3d-backend':'cpu-reference','x-map-3d-cache':'rendered','x-map-3d-geometry-relief':'synthetic-roof-only;requested-cm=20;source-faces=9;added-triangles=45'}
    fresh=validate_variant_response(row,row['params'],headers,19)['geometry_relief'];self.assertEqual(fresh['added_triangles'],45)
    cached=validate_variant_response(row,row['params'],dict(headers,**{'x-map-3d-cache':'hit','x-map-3d-geometry-relief':'synthetic-roof-only;requested-cm=20;cached-counts-unavailable'}),19)['geometry_relief']
    self.assertEqual(summarize_relief([fresh,cached])['status'],'confirmed-changed-geometry');self.assertEqual(summarize_relief([cached])['status'],'cached-counts-unavailable')
    zero=validate_variant_response(row,row['params'],dict(headers,**{'x-map-3d-geometry-relief':'synthetic-roof-only;requested-cm=20;source-faces=0;added-triangles=0'}),19)['geometry_relief'];self.assertEqual(summarize_relief([zero])['status'],'no-eligible-roof-in-rendered-tiles')
    with self.assertRaises(RuntimeError):validate_variant_response(row,row['params'],dict(headers,**{'x-map-3d-geometry-relief':'inactive-below-z19'}),18)
    with self.assertRaises(RuntimeError):validate_variant_response(row,row['params'],dict(headers,**{'x-map-3d-geometry-relief':'synthetic-roof-only;requested-cm=30;source-faces=9;added-triangles=45'}),19)

 def test_cli_selected_profiles_and_relief_mock(self):
    raw=io.BytesIO();Image.new('RGBA',(256,256),(20,30,40,255)).save(raw,format='PNG');payload=raw.getvalue();requests=[]
    class Handler(BaseHTTPRequestHandler):
        def log_message(self,*args):pass
        def do_GET(self):
            if self.path.startswith('/tiles3d/capabilities'):
                self.send_response(200);self.send_header('Content-Type','application/json');self.end_headers();self.wfile.write(json.dumps(CAPS).encode());return
            url=urllib.parse.urlsplit(self.path);q=urllib.parse.parse_qs(url.query);requests.append((url.path,q));self.send_response(200);self.send_header('Content-Type','image/png');self.send_header('X-Map-3D-Terrain','dem');self.send_header('X-Map-3D-Terrain-Surface','dsm');self.send_header('X-Map-3D-Terrain-Grounding','approximate-dsm');self.send_header('X-Map-3D-Backend','cpu-bvh-raytrace' if q.get('renderer')==['raytrace'] else 'cpu-reference')
            if q.get('sensor',['none'])!=['none']:self.send_header('X-Map-Imagery','synthetic-scene-not-satellite')
            if q.get('renderer')==['raytrace']:self.send_header('X-Map-3D-Raytrace',RAYTRACE_V15)
            if 'cloud_type' in q:self.send_header('X-Map-3D-Cloud-Type',q['cloud_type'][0])
            if q.get('geometry_relief_cm',['0'])[0]!='0':self.send_header('X-Map-3D-Cache','rendered');self.send_header('X-Map-3D-Geometry-Relief',f'synthetic-roof-only;requested-cm={q["geometry_relief_cm"][0]};source-faces=12;added-triangles=72')
            self.end_headers();self.wfile.write(payload)
    server=ThreadingHTTPServer(('127.0.0.1',0),Handler);threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
      with tempfile.TemporaryDirectory() as d:
        root=Path(d);manifest=root/'manifest.json';manifest.write_text(json.dumps({'bbox':[7.4,43.7,7.5,43.8],'source':{'osm':{'sha256':'a'*64}},'camera':{'lon':7.43,'lat':43.74,'zoom':18},'terrain_grounding':{'surface_kind':'dsm','grounding_mode':'approximate-dsm'},'files':{'config.json':{'sha256':'b'*64},'data/dem-native.tif':{'sha256':'c'*64}}}))
        args=[sys.executable,str(HERE/'gallery.py'),f'http://127.0.0.1:{server.server_port}',str(root/'gallery'),'--manifest',str(manifest)]
        cloud=subprocess.run(args+['--variants','60-cloud-cumulus'],check=True,capture_output=True,text=True);self.assertIn('larger than prepared',cloud.stdout);self.assertTrue(all(p.startswith('/tiles3d/18/') for p,q in requests));requests.clear()
        bad=subprocess.run(args+['--zoom','18','--variants','67-roof-relief-20'],capture_output=True,text=True);self.assertNotEqual(bad.returncode,0);self.assertFalse(requests)
        subprocess.run(args+['--variants','66-roof-relief-reference,67-roof-relief-20'],check=True,capture_output=True,text=True);self.assertTrue(all(p.startswith('/tiles3d/19/') for p,q in requests));requests.clear()
        subprocess.run(args+['--zoom','18','--variants','64-ray-fog-shafts-day'],check=True,capture_output=True,text=True);self.assertTrue(all(q.get('renderer')==['raytrace'] for p,q in requests))
        data=json.loads((root/'gallery'/'catalog.json').read_text(encoding='utf-8'));rows={i['variant']:i for i in data['items'] if 'variant' in i};self.assertEqual(rows['60-cloud-cumulus']['cloud_type'],'cumulus');self.assertEqual(rows['67-roof-relief-20']['geometry_relief_summary']['status'],'confirmed-changed-geometry');self.assertEqual(rows['64-ray-fog-shafts-day']['raytrace_volume_capability'],RAYTRACE_VOLUME_GEOMETRY);self.assertEqual(rows['67-roof-relief-20']['params']['zoom'],19)
        for item in rows.values():self.assertEqual(item['sha256'],sha(root/'gallery'/item['file']))
        requests.clear()
        subprocess.run(args+['--zoom','18'],check=True,capture_output=True,text=True)
        self.assertEqual(len(requests),24) # only six primary variants x four tiles
        result=json.loads((root/'gallery'/'gallery-metrics.json').read_text(encoding='utf-8'))
        self.assertEqual([r['name'] for r in result['variants']],[r['id'] for r in catalog()['primary_items']])
        after=json.loads((root/'gallery'/'catalog.json').read_text(encoding='utf-8'))
        self.assertTrue(all(any(v['file']==item['file'] and v['sha256']==item['sha256'] for v in after['items']) for item in rows.values()),"legacy gallery PNGs remain intact")

    finally:server.shutdown();server.server_close()

if __name__=='__main__':unittest.main()
