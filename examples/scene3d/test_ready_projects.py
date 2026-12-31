"""Regression tests for the ready style projects + camera preset contract."""
import copy
import json
from pathlib import Path
import tempfile
import unittest
from scene_catalog import catalog,profiles
from project_presets import styled,provision
from regional_sources import sha


class ReadyProjectTests(unittest.TestCase):
 def test_camera_presets_ray_and_imagery(self):
    empty=catalog();full=catalog('real-imagery');items=full['items'];ids={i['id'] for i in items}
    self.assertEqual(len(ids),len(items));self.assertEqual(len(items),69)
    self.assertEqual(len(profiles()),5)
    self.assertTrue(all(not i['available'] for i in empty['items'] if i['requires_imagery']))
    self.assertTrue(all(i['available'] and i['params']['imagery']=='real-imagery' for i in items if i['requires_imagery']))
    for i in [i for i in items if i['params'].get('renderer')=='raytrace']:
        self.assertTrue(i['experimental']);self.assertEqual(i['mode'],'png');self.assertEqual(i['params']['light_quality'],0)
    self.assertTrue({'43-dawn','44-sunset','45-bright','13-mono','14-pan-070','15-pan-143'}<=ids)
    self.assertTrue(any(i['mode']=='live' for i in items));self.assertEqual({i['params']['cloud_type'] for i in items if 'cloud_type' in i['params']},{'cumulus','stratus','cirrus','cumulonimbus'});self.assertTrue(all(i.get('gallery_opt_in') and i.get('min_zoom')==19 and i['mode']=='png' for i in items if 'geometry_relief_cm' in i['params']));self.assertTrue(all('sensor' not in i['params'] for i in items if i['mode']=='live'))

 def test_group_order_and_style_definitions(self):
    ids=['land','sea','forest','major-roads','streams','buildings','trees','lamps','real-imagery']
    style={'fill':[.5,.4,.3,1],'stroke':[.2,.2,.2,1],'point':[.4,.4,.4,1],'scene3d':{'role':'ground','material':{'kind':'ground'}}}
    draft={'title':'Configured','sources':[{'kind':'configured','id':i,'layer_id':i} for i in ids],'nodes':[{'kind':'layer','id':i,'title':i,'source_id':i,'style':copy.deepcopy(style)} for i in ids]}
    output=styled(draft,profiles()[1]);self.assertEqual([n['id'] for g in output['nodes'] for n in g['children']],ids);self.assertEqual(output['sources'],draft['sources']);self.assertEqual(len(output['style_library']),len(ids)-1)
    self.assertNotEqual(output['nodes'][0]['children'][0]['style']['fill'],draft['nodes'][0]['style']['fill']);self.assertEqual(output['nodes'][-1]['children'][0]['style'],draft['nodes'][-1]['style'])

 def test_provision_is_idempotent_and_preserves_edits_mock(self):
    with tempfile.TemporaryDirectory() as d:
        root=Path(d);(root/'gallery').mkdir();cfg={'attribution':'OSM and Copernicus fixture','view':{'lon':1,'lat':1,'zoom':16},'layers':[{'id':'land'}]};(root/'config.json').write_text(json.dumps(cfg));manifest=root/'manifest.json';manifest.write_text(json.dumps({'files':{'config.json':{'sha256':sha(root/'config.json')}},'source':{'osm':{'sha256':'a'*64}}}))
        class Mock:
            def __init__(self):self.projects={};self.writes=0
            def call(self,path,method='GET',body=None,revision=None):
                if path=='/healthz':return {'public_viewer':False,'attribution':cfg['attribution'],'view':cfg['view']}
                if path=='/layers':return cfg['layers']
                if path=='/api/projects':return {'enabled':True,'projects':[{'id':i} for i in self.projects]}
                key=path.rsplit('/',1)[1]
                if method=='POST':
                    self.writes+=1;assert key not in self.projects
                    self.projects[key]={'revision':'1-'+'a'*64,'active':{'title':body['title'],'sources':[{'kind':'configured','id':'land','layer_id':'land'}],'nodes':[{'kind':'layer','id':'land','title':'Ground','source_id':'land','style':{'fill':[.2,.2,.2,1],'stroke':[.2,.2,.2,1],'point':[.2,.2,.2,1]}}]},'applied':True}
                elif method=='PUT':
                    self.writes+=1;assert revision==self.projects[key]['revision'];self.projects[key]={'revision':'2-'+'b'*64,'active':body,'applied':True}
                return copy.deepcopy(self.projects[key])
        api=Mock();first=provision('http://127.0.0.1:8087',manifest,api);self.assertEqual(len(first['projects']),5);self.assertEqual(api.writes,10)
        changed=api.projects['scene-natural'];changed['active']['title']='Operator edit';changed['revision']='3-'+'c'*64
        second=provision('http://127.0.0.1:8087',manifest,api);self.assertEqual(api.writes,10);preserved=next(p for p in second['projects'] if p['id']=='scene-natural');self.assertEqual(preserved['title'],'Operator edit');self.assertEqual(preserved['revision'],changed['revision'])
        self.assertTrue((root/'gallery'/'projects.json').exists())

if __name__=='__main__':unittest.main()
