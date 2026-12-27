#!/usr/bin/env python3
"""Lightweight source-integrity, style and SVG library tests; no geodata calls."""
import copy,json,re,unittest,xml.etree.ElementTree as ET
from pathlib import Path
from prepare_osm import (thematic,classify,priority,quarter_classification,quarter_tags,
                         settlement_contexts,contained_settlement,QUARTER_CLASS,QUARTER_BASIS)
from materialize_preset import HERE,PRESETS,flattened,load,materialize,read

class Presets(unittest.TestCase):
    @classmethod
    def setUpClass(cls):cls.base=read(HERE/'config.json')
    def test_cartographic_attributes_and_coverage(self):
        tags=thematic({'name':'Station','other_tags':'"public_transport"=>"stop_position","ref"=>"A 8","contact:phone"=>"secret","height"=>"25","name"=>"Other"'})
        self.assertEqual(tags,{'name':'Station','public_transport':'stop_position','ref':'A 8','height':'25'})
        self.assertEqual(classify('points',tags),('public_transport','stop_position'))
        self.assertGreater(priority('place','city','Test City',{}),priority('natural','tree','',{}))
        self.assertEqual(len(self.base['layers']),29)
        self.assertEqual(sum(l.get('visible',True) for l in self.base['layers']),26)
        self.assertEqual(classify('multipolygons',{'leisure':'swimming_pool'}),('water','swimming_pool'))
        self.assertEqual(next(l['style']['fill'][3] for l in self.base['layers'] if l['id']=='other-areas'),0)
        for l in self.base['layers']:
            g=l.get('style',{}).get('generalization')
            if g:self.assertGreaterEqual(g['max_zoom'],l.get('min_zoom',0),l['id'])
    def test_all_presets_preserve_same_sources_and_order(self):
        expected_ids=[l['id'] for l in self.base['layers']]
        for slug in PRESETS:
            with self.subTest(slug=slug):
                draft=load(slug);output=materialize(self.base,draft)
                self.assertEqual([x['id'] for x in output['layers']],expected_ids)
                self.assertEqual(output['catalog'],self.base['catalog']);self.assertEqual(output['attribution'],self.base['attribution'])
                self.assertEqual(output['view'],self.base['view'])
                for a,b in zip(output['layers'],self.base['layers']):
                    for k,v in b.items():
                        if k not in ('style','min_zoom','max_zoom','visible','opacity'):self.assertEqual(a[k],v)
    def test_road_and_label_hierarchy_palette_different(self):
        palettes=set()
        for slug in PRESETS:
            layers={n['id']:n for n in flattened(load(slug)['nodes'])}
            w=[layers[id]['style']['width'] for id in ('major-roads','secondary-roads','minor-roads','paths')]
            self.assertGreater(w[0],w[1]);self.assertGreater(w[1],w[2]);self.assertGreater(w[2],w[3]);palettes.add(tuple(layers['major-roads']['style']['stroke']))
            self.assertLess(layers['major-roads']['min_zoom'],layers['minor-roads']['min_zoom']);self.assertLess(layers['places']['style']['label']['min_zoom'],layers['poi']['style']['label']['min_zoom'])
            self.assertGreater(layers['places']['style']['label']['size'],layers['poi']['style']['label']['size'])
            for k in ('minor-roads','secondary-roads','major-roads','streams'):
                self.assertEqual(layers[k]['style']['label']['line_layout'],'follow_curve')
                self.assertEqual(layers[k]['style']['label']['max_turn_deg'],45 if k=='streams' else 35)
            for k in ('paths','railways'):self.assertIs(layers[k]['style']['line_grade'],True)
            self.assertGreater(layers['index-contours']['style']['width'],layers['contours']['style']['width'])
            self.assertEqual(layers['heights']['style']['label']['field'],'ELEV');self.assertIn(layers['heights']['style']['label']['suffix'],(' м',' m'))
        self.assertEqual(len(palettes),len(PRESETS))
        osm={n['id']:n for n in flattened(load('osm-overview')['nodes'])};self.assertFalse(osm['hillshade']['visible']);self.assertFalse(osm['contours']['visible']);self.assertFalse(osm['heights']['visible'])
    def test_preserves_new_base_geometry_and_font_fields(self):
        base=copy.deepcopy(self.base);buildings=next(l for l in base['layers'] if l['id']=='buildings')
        buildings['style']['generalization']={'aggregate_buildings':True};buildings['style']['building_aggregation']={'min_scale_denominator':95000}
        places=next(l for l in base['layers'] if l['id']=='places');places['style']['point_declutter']={'priority_field':'label_priority','buffer_px':7};places['style']['label']['font_weight']='bold';places['style']['label']['priority_field']='label_priority'
        cfg=materialize(base,load('russian-topo'));layers={l['id']:l for l in cfg['layers']};self.assertTrue(layers['buildings']['style']['building_aggregation']['separate_feature_fill']);self.assertEqual(next(l for l in materialize(base,load('osm-overview'))['layers'] if l['id']=='buildings')['style']['building_aggregation'],buildings['style']['building_aggregation']);self.assertEqual(layers['buildings']['style']['generalization'],buildings['style']['generalization']);self.assertEqual(layers['places']['style']['label']['font_weight'],'bold');self.assertEqual(layers['places']['style']['label']['priority_field'],'label_priority');self.assertEqual(layers['places']['style']['point_declutter'],places['style']['point_declutter']);self.assertGreaterEqual(layers['buildings']['min_zoom'],next(l['min_zoom'] for l in self.base['layers'] if l['id']=='buildings'))
    def test_soviet_color_semantics_follow_reference(self):
        ru={n['id']:n for n in flattened(load('russian-topo')['nodes'])}
        def rgb(id,field):return ''.join(f'{round(x*255):02x}' for x in ru[id]['style'][field][:3])
        self.assertEqual(rgb('water','fill'),'aed8de');self.assertEqual(rgb('contours','stroke'),'946340');self.assertEqual(rgb('major-roads','stroke'),'faa34c');self.assertEqual(rgb('green','fill'),'c4d69f');self.assertEqual(rgb('coastline','stroke'),'36728b')
    def test_russian_zoom_paper_and_relief(self):
        extras={'paper-background','hillshade-light','rural-settlement'}
        russian={n['id']:n for n in flattened(load('russian-topo')['nodes'])}
        white=russian['paper-background'];shade=russian['hillshade-light']
        self.assertEqual(white['style']['fill'],[1,1,1,1]);self.assertEqual(white['style']['stroke'][3],0)
        self.assertEqual(white['opacity'],1);self.assertEqual((white['min_zoom'],white['max_zoom']),(10,22))
        self.assertEqual((shade['min_zoom'],shade['max_zoom']),(10,22));self.assertEqual(shade['opacity'],.2)
        self.assertEqual(shade['hillshade']['blend'],'overlay');self.assertEqual(russian['hillshade']['opacity'],.67)
        for id in ('relief','hillshade','natural-areas'):
            self.assertEqual(russian[id]['max_zoom'],9,id)
        for id in ('green','forest'):self.assertEqual(russian[id]['max_zoom'],22,id)
        self.assertEqual(russian['landuse']['max_zoom'],22)
        self.assertEqual(russian['landuse']['style']['feature_zoom']['default_range'],[0,0])
        self.assertEqual(russian['landuse']['style']['feature_zoom']['categories']['farmland'],[8,9])
        self.assertEqual(russian['water']['max_zoom'],22)
        for slug in PRESETS:
            other={n['id'] for n in flattened(load(slug)['nodes'])}
            if slug!='russian-topo':
                self.assertFalse(other & extras)
                cfg={l['id']:l for l in materialize(self.base,load(slug))['layers']}
                self.assertFalse(any(cfg[id]['visible'] for id in extras))
                self.assertEqual(cfg['relief']['max_zoom'],22)
        ring=read(HERE/'data'/'paper-background.geojson')['features'][0]['geometry']['coordinates'][0]
        self.assertEqual((min(p[0] for p in ring),max(p[0] for p in ring)),(-180,180))
        self.assertEqual((min(p[1] for p in ring),max(p[1] for p in ring)),(-85.0511287798066,85.0511287798066))
    def test_quarter_evidence_priority_and_no_invented_classes(self):
        cases=[
            ({'building:fireproof':'yes','place':'village'},'noncombustible','explicit_fireproof_tag'),
            ({'building:material':'concrete','place':'town'},'noncombustible','material_proxy:concrete'),
            ({'building:material':'brick','fireproof':'no','place':'village'},'rural','direct_place:village'),
            ({'building:fireproof':'yes','fireproof':'no','building:material':'stone'},'unknown','unclassified'),
            ({'building:fireproof':'yes','building:material':'wood;brick'},'unknown','unclassified'),
            ({'building:material':'brick;wood'},'unknown','unclassified'),
            ({'place':'town'},'urban_type','direct_place:town'),
            ({'place':'urban_type_settlement'},'urban_type','direct_place:urban_type_settlement'),
            ({'place':'hamlet'},'rural','direct_place:hamlet'),
            ({'place':'city','name':'Test City'},'unknown','unclassified'),
            ({'building':'yes','name':'Concrete Village'},'unknown','unclassified'),
        ]
        for tags,cls,basis in cases:
            self.assertEqual(quarter_classification(tags),(cls,basis),tags)
        self.assertEqual(quarter_classification({'place':'city'},'rural'),('unknown','unclassified'))
        self.assertEqual(quarter_classification({},'urban_type'),('urban_type','contained_place_polygon'))
        self.assertNotIn(QUARTER_CLASS,thematic({'other_tags':'"map:quarter_class"=>"noncombustible"'}))
        self.assertEqual(quarter_tags({'landuse':'farmland'},'landuse','farmland',{}),{'landuse':'farmland'})
        q=quarter_tags({'landuse':'residential'},'landuse','residential',{})
        self.assertEqual((q[QUARTER_CLASS],q[QUARTER_BASIS]),('unknown','unclassified'))
        ru={n['id']:n for n in flattened(load('russian-topo')['nodes'])}
        for id in ('landuse','buildings'):
            f=ru[id]['style']['feature_fill']
            self.assertEqual(f['field'],'tags.map:quarter_class')
            self.assertEqual(set(f['categories']),{'noncombustible','urban_type','rural','unknown'})
            self.assertEqual(len({tuple(c) for c in f['categories'].values()}),4 if id=='landuse' else 1)
            if id=='buildings':self.assertEqual(set(tuple(c) for c in f['categories'].values()),{(0,0,0,1)})
        self.assertTrue(ru['buildings']['style']['building_aggregation']['separate_feature_fill'])
    def test_black_buildings_light_rural_and_crisp_labels(self):
        ru={n['id']:n for n in flattened(load('russian-topo')['nodes'])}
        self.assertEqual(ru['buildings']['style']['fill'],[0,0,0,1])
        self.assertEqual(ru['buildings']['style']['stroke'],[0,0,0,1])
        palette=ru['landuse']['style']['feature_fill']['categories']
        self.assertEqual(palette['unknown'],[1,1,1,1])
        self.assertEqual(ru['landuse']['style']['stroke'][3],0)
        rural=ru['rural-settlement']
        self.assertEqual(rural['style']['fill'],palette['rural'])
        ordered=[n['id'] for n in flattened(load('russian-topo')['nodes'])]
        self.assertLess(ordered.index('landuse'),ordered.index('rural-settlement'))
        self.assertLess(ordered.index('rural-settlement'),ordered.index('buildings'))
        self.assertEqual(rural['style']['feature_zoom']['field'],'tags.place')
        self.assertEqual(rural['style']['feature_zoom']['categories'],{'village':[10,22],'hamlet':[10,22]})
        for layer in ru.values():
            label=layer['style'].get('label')
            if label:
                self.assertEqual(label['halo'],[1,1,1,1])
                self.assertGreaterEqual(label['halo_width'],1.75)
                self.assertGreaterEqual(label['size'],11)
        for layer in ru['landuse']['style']['feature_zoom']['categories'].values():self.assertIn(layer,([8,9],[10,22]))
    def test_real_geometry_containment_no_nearest_or_crossing_inference(self):
        try:from osgeo import ogr
        except ImportError:self.skipTest('GDAL Python geometry bindings unavailable')
        def box(x0,y0,x1,y1):
            return {'type':'Polygon','coordinates':[[[x0,y0],[x1,y0],[x1,y1],[x0,y1],[x0,y0]]]}
        def context(place,geometry):
            return {'type':'Feature','properties':{'place':place},'geometry':geometry}
        town=box(0,0,10,10);village=box(20,0,30,10)
        contexts=settlement_contexts([context('town',town),context('village',village),
                                      context('village',{'type':'Point','coordinates':[40,0]})])
        self.assertEqual(len(contexts),2)
        self.assertEqual(contained_settlement(box(1,1,2,2),contexts),'urban_type')
        self.assertEqual(contained_settlement(box(21,1,22,2),contexts),'rural')
        self.assertIsNone(contained_settlement(box(9,1,11,2),contexts))
        self.assertIsNone(contained_settlement(box(39,1,40,2),contexts))
        ambiguous=settlement_contexts([context('town',town),context('village',box(2,2,8,8))])
        self.assertIsNone(contained_settlement(box(3,3,4,4),ambiguous))
        # A hole in a mapped settlement is not a classified area.
        holed=box(0,0,10,10);holed['coordinates'].append([[3,3],[3,7],[7,7],[7,3],[3,3]])
        self.assertIsNone(contained_settlement(box(4,4,5,5),settlement_contexts([context('town',holed)])))
        built=quarter_tags({'building':'yes'},'building','yes',box(21,1,22,2),contexts)
        self.assertEqual((built[QUARTER_CLASS],built[QUARTER_BASIS]),('rural','contained_place_polygon'))
    def test_russian_road_masks(self):
        ru={n['id']:n for n in flattened(load('russian-topo')['nodes'])}
        masks=[ru[id]['style']['spatial_mask'] for id in ('minor-roads','secondary-roads','major-roads')]
        for mask in masks:
            self.assertEqual(mask['inside_stroke'],[1,1,1,1])
            self.assertEqual(mask['sources'][0]['layer_id'],'landuse')
            self.assertEqual(mask['sources'][0]['filter'],{'field':'tags.map:quarter_class','op':'in','values':['noncombustible','urban_type']})
            self.assertEqual(len(mask['sources']),2)
            self.assertEqual(mask['sources'][1]['layer_id'],'rural-settlement')
            self.assertEqual(mask['sources'][1]['operation'],'exclude')
            self.assertEqual(mask['sources'][1]['filter'],{'field':'tags.place','op':'in','values':['village','hamlet']})
            self.assertEqual((mask['sources'][1]['min_zoom'],mask['sources'][1]['max_zoom']),(10,22))
            self.assertEqual(mask['sources'][1]['buffer_m'],0)
            self.assertEqual((mask['sources'][0]['min_zoom'],mask['sources'][0]['max_zoom']),(10,22))
            self.assertEqual(mask['sources'][0]['buffer_m'],0)
        self.assertEqual(masks[0],masks[1]);self.assertEqual(masks[1],masks[2])
        self.assertNotIn('spatial_mask',ru['paths']['style'])
    def test_rejects_source_remap_widened_zooms_and_unsafe_style_data(self):
        for fn in (lambda d:d['sources'][0].update(layer_id='../../elsewhere'),lambda d:flattened(d['nodes'])[0].update(path='/etc/passwd'),lambda d:next(x for x in flattened(d['nodes']) if x['id']=='paths').update(min_zoom=0),lambda d:flattened(d['nodes'])[2]['style'].update(fill=[-1,2,3,4]),lambda d:flattened(d['nodes'])[3]['style'].update(unknown='value'),lambda d:next(x for x in flattened(d['nodes']) if x['id']=='places')['style']['label'].update(field='secret'),lambda d:d['nodes'].reverse()):
            preset=copy.deepcopy(load('russian-topo'));fn(preset)
            with self.assertRaises(ValueError):materialize(self.base,preset)
    def test_civil_poi_catalog_matches_civil_categories(self):
        manifest=read(HERE.parents[2]/'examples'/'presets'/'symbols'/'manifest.json')
        categories={c for e in manifest['items'] if e['kind']=='point' for c in e['osm_categories']}
        poi=next(n for t in self.base['catalog']['trees'] for n in t['nodes'] if n.get('layer_id')=='poi')
        configured={v['value'] for v in poi['filter']['children'][0]['children'] if v['column']=='category'}
        self.assertTrue(configured<=categories)
        russian=next(n for n in flattened(load('russian-topo')['nodes']) if n['id']=='poi');self.assertTrue(russian['style']['civil_symbols']);self.assertEqual(russian['min_zoom'],14)
        self.assertFalse(configured-categories)
    def test_original_svg_library_static_subset(self):
        p=HERE.parents[2]/'examples'/'presets'/'symbols';m=read(p/'manifest.json');entries=m['items'];self.assertEqual(len(entries),len(list(p.glob('*.svg'))));self.assertGreaterEqual(len(entries),50);self.assertEqual(len({x['id'] for x in entries}),len(entries))
        allowed={'svg','g','path','rect','circle','ellipse','line','polygon','polyline'};attrs={'viewBox','width','height','fill','stroke','stroke-width','stroke-linejoin','stroke-linecap','fill-rule','opacity','fill-opacity','stroke-opacity','d','x','y','x1','x2','y1','y2','cx','cy','r','rx','ry','points','transform'};ns='{http://www.w3.org/2000/svg}'
        for entry in entries:
            with self.subTest(symbol=entry['id']):
                self.assertRegex(entry['id'],r'^[a-z0-9-]+$');self.assertEqual(entry['file'],entry['id']+'.svg');data=(p/entry['file']).read_text();self.assertLess(len(data),65536);self.assertNotRegex(data,r'<!|<\?|&|\b(?:href|style|onload)\s*=')
                tree=ET.fromstring(data);self.assertEqual(tree.tag,ns+'svg');self.assertEqual(tree.get('viewBox'),'0 0 32 32');self.assertEqual(tree.get('width'),'32');self.assertEqual(tree.get('height'),'32')
                for e in tree.iter():
                    self.assertTrue(e.tag.startswith(ns) and e.tag[len(ns):] in allowed);self.assertLessEqual(set(e.attrib),attrs);self.assertFalse((e.text or '').strip())
                self.assertIn(entry['anchor'],('center','bottom'));self.assertGreater(entry['nominal_size_px'],0)
                if entry['kind']=='point':self.assertEqual(entry['renderer_support'],'point-image-import')
                else:self.assertEqual(entry['renderer_support'],'polygon-fill-import');self.assertIn('pattern_defaults',entry)
        self.assertGreaterEqual(sum(e['kind']=='polygon-pattern' for e in entries),12)

if __name__=='__main__':unittest.main()
