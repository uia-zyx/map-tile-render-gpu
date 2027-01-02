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
    self.assertEqual(len(ids),len(items));self.assertEqual(len(items),87)
    self.assertEqual(len(profiles()),16)
    deep=next(i for i in items if i['id']=='81-night-deep-grain')
    night=next(i for i in items if i['id']=='02-3d-night')
    self.assertEqual(night['mode'],'both');self.assertEqual(deep['mode'],'png');self.assertTrue(deep['gallery_opt_in'])
    self.assertEqual(deep['params']['lighting'],'night');self.assertLess(deep['params']['exposure'],-50);self.assertGreater(deep['params']['noise'],0)
    self.assertTrue(all(not i['available'] for i in empty['items'] if i['requires_imagery']))
    self.assertTrue(all(i['available'] and i['params']['imagery']=='real-imagery' for i in items if i['requires_imagery']))
    for i in [i for i in items if i['params'].get('renderer')=='raytrace']:
        self.assertTrue(i['experimental']);self.assertEqual(i['mode'],'png');self.assertEqual(i['params']['light_quality'],0)
    self.assertTrue({'43-dawn','44-sunset','45-bright','13-mono','14-pan-070','15-pan-143'}<=ids)
    self.assertTrue(any(i['mode']=='live' for i in items));self.assertEqual({i['params']['cloud_type'] for i in items if 'cloud_type' in i['params']},{'cumulus','stratus','cirrus','cumulonimbus'});self.assertTrue(all(i.get('gallery_opt_in') and i.get('min_zoom')==19 and i['mode']=='png' for i in items if 'geometry_relief_cm' in i['params']));self.assertTrue(all('sensor' not in i['params'] for i in items if i['mode']=='live'))

 def test_six_primary_photographic_choices_share_physical_source(self):
    rows=catalog()['primary_items']
    self.assertEqual([i['id'] for i in rows],['photo-spring','photo-summer','photo-autumn','photo-winter','photo-day-mono','photo-night-mono'])
    self.assertEqual({i['project_style'] for i in rows},{'scene-aerial'})
    self.assertEqual([i['params']['season'] for i in rows[:4]],['spring','summer','autumn','winter'])
    self.assertTrue(all(i['params']['tilt']==0 and i['params']['gsd_cm']==70 and not i['requires_imagery'] and not i['experimental'] for i in rows))
    self.assertEqual([i['params']['sensor'] for i in rows],['optical']*4+['pan','pan'])
    self.assertEqual([i['params']['lighting'] for i in rows],['day']*5+['night'])
    self.assertEqual([i['mode'] for i in rows],['both']*4+['png','png'])
    self.assertTrue(all('fallback_height' not in i['params'] and 'geometry_relief_cm' not in i['params'] and 'layers' not in i['params'] and 'dem' not in i['params'] for i in rows))
    self.assertEqual(catalog('real-imagery')['primary_items'],rows)

 def test_new_material_styles_are_distinct_and_selectable(self):
    styles=profiles();new=styles[5:]
    self.assertEqual(len(new),11)
    self.assertEqual(len({tuple(sorted(x['colors'].items())) for x in new}),11)
    expected=set(styles[1]['colors'])
    for item in new:
        self.assertEqual(set(item['colors']),expected)
        self.assertNotEqual(item['colors']['land'],item['colors']['water'])
        self.assertNotEqual(item['colors']['urban'],item['colors']['forest'])
    linked={i['project_style']:i for i in catalog()['items'] if i['id'][:2].isdigit() and 70<=int(i['id'][:2])<=80}
    self.assertEqual(set(linked),{p['id'] for p in new})
    self.assertTrue(all(i['available'] and not i['requires_imagery'] and i['gallery_opt_in'] for i in linked.values()))
    self.assertEqual(linked['scene-silver']['params']['sensor'],'pan')
    self.assertEqual(linked['scene-frost']['params']['season'],'winter')
    self.assertEqual(linked['scene-autumn']['params']['season'],'autumn')
    self.assertEqual(linked['scene-spring']['params']['season'],'spring')
    self.assertEqual(linked['scene-ruby']['params']['sensor'],'none')
    self.assertEqual(sum(i['available'] for i in catalog()['items']),76)

 def test_group_order_and_style_definitions(self):
    ids=['land','sea','forest','major-roads','streams','buildings','trees','lamps','real-imagery']
    style={'fill':[.5,.4,.3,1],'stroke':[.2,.2,.2,1],'point':[.4,.4,.4,1],'scene3d':{'role':'ground','material':{'kind':'ground'}}}
    draft={'title':'Configured','sources':[{'kind':'configured','id':i,'layer_id':i} for i in ids],'nodes':[{'kind':'layer','id':i,'title':i,'source_id':i,'style':copy.deepcopy(style)} for i in ids]}
    output=styled(draft,profiles()[1]);self.assertEqual([n['id'] for g in output['nodes'] for n in g['children']],ids);self.assertEqual(output['sources'],draft['sources']);self.assertEqual(len(output['style_library']),len(ids)-1)
    self.assertNotEqual(output['nodes'][0]['children'][0]['style']['fill'],draft['nodes'][0]['style']['fill']);self.assertEqual(output['nodes'][-1]['children'][0]['style'],draft['nodes'][-1]['style'])

 def test_canonical_profiles_keep_all_physical_source_and_geometry_settings(self):
    from synthetic_vehicles import vehicle_layers
    raw=json.loads((Path(__file__).parent/'style.json').read_text())['layers']+vehicle_layers()
    physical={'land','sea','urban','forest','parks','rock','water','major-roads','minor-roads','paths','streams','buildings','trees','lamps'}
    byid={l['id']:l for l in raw}
    self.assertTrue(all(byid[id]['style']['scene3d'].get('source_detail') is True for id in physical))
    self.assertTrue(all(not byid[id]['style']['generalize'] for id in physical))
    self.assertEqual(byid['illustrative-park-trees']['min_zoom'],17)
    self.assertEqual(byid['forest']['style']['scene3d']['assets']['min_zoom'],15)
    self.assertEqual(byid['lamps']['style']['scene3d']['assets']['min_zoom'],15)
    for id in ('illustrative-park-trees','illustrative-sedans','illustrative-vans'):
        self.assertFalse(byid[id]['style']['scene3d'].get('source_detail',False))
        self.assertGreaterEqual(byid[id]['style']['scene3d']['assets']['min_zoom'],15 if id.startswith('illustrative-') and id.endswith(('sedans','vans')) else 17)
    draft={'title':'Configured','sources':[{'kind':'configured','id':l['id'],'layer_id':l['id']} for l in raw], 'nodes':[dict(copy.deepcopy(l),kind='layer',source_id=l['id']) for l in raw]}
    def geometry(d):
        nodes=copy.deepcopy(d['nodes']);nodes=[n for g in nodes for n in g['children']]
        for n in nodes:
            # Fill/stroke/point alpha remains significant for geometry.
            for k in ('fill','stroke','point'): n['style'][k][:3]=[0,0,0]
            n['style']['scene3d'].pop('color',None)
        return (d['sources'],nodes)
    base=geometry(styled(draft,profiles()[0]))
    for p in profiles():self.assertEqual(geometry(styled(draft,p)),base,p['id'])
    self.assertTrue(all('fallback_height' not in p['params'] and 'layers' not in p['params'] and 'dem' not in p['params'] for p in catalog()['items']))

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
        api=Mock();first=provision('http://127.0.0.1:8087',manifest,api);self.assertEqual(len(first['projects']),16);self.assertEqual(api.writes,32)
        changed=api.projects['scene-natural'];changed['active']['title']='Operator edit';changed['revision']='3-'+'c'*64
        second=provision('http://127.0.0.1:8087',manifest,api);self.assertEqual(api.writes,32);preserved=next(p for p in second['projects'] if p['id']=='scene-natural');self.assertEqual(preserved['title'],'Operator edit');self.assertEqual(preserved['revision'],changed['revision'])
        self.assertTrue((root/'gallery'/'projects.json').exists())

if __name__=='__main__':unittest.main()

