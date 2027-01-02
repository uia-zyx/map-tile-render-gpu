import unittest
from synthetic_vehicles import illustrative_vehicles, vehicle_layers
def line(a,b,**tags):
    return {'type':'Feature','geometry':{'type':'LineString','coordinates':[a,b]},'properties':{'highway':'residential','osm_id':'1',**tags}}
class TrafficTest(unittest.TestCase):
    def test_seed_density_heading(self):
        road=line([7,43],[7,43.008])
        a=illustrative_vehicles([road],15,1);b=illustrative_vehicles([road],15,1)
        self.assertEqual(a,b);self.assertNotEqual(a,illustrative_vehicles([road],15,2))
        points=[f for fs in a.values() for f in fs];self.assertGreater(len(points),4)
        self.assertTrue(all(f['geometry']['coordinates'][0]==7 and f['properties']['synthetic'] and f['properties']['heading_deg'] in (0,180) for f in points))
        self.assertEqual(sum(map(len,illustrative_vehicles([road],0).values())),0)
        self.assertEqual(a,illustrative_vehicles([line([7,43.008],[7,43])],15,1))
        self.assertEqual(a,illustrative_vehicles([road,road],15,1))
    def test_no_bridge_pedestrian_or_tunnel(self):
        roads=[line([7,43],[7,43.008],bridge='yes'),line([7,43],[7,43.008],highway='pedestrian'),line([7,43],[7,43.008],tunnel='yes'),line([7,43],[7,43.008],access='private'),line([7,43],[7,43.008],motor_vehicle='no')]
        self.assertEqual(sum(map(len,illustrative_vehicles(roads,30).values())),0)
        self.assertEqual(len(vehicle_layers()),2)
        self.assertTrue(all(l['style']['scene3d']['assets']['min_zoom']==15 for l in vehicle_layers()))
        with self.assertRaises(ValueError):illustrative_vehicles([],31)
if __name__=='__main__':unittest.main()
