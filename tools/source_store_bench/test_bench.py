import unittest
from bench import xyz,tile_bbox,overlap,envelope,partitions,expected,digest,stats
from shapely.geometry import LineString,Polygon
from shapely import to_wkb

class TestBench(unittest.TestCase):
    def test_partition_envelope_spanning(self):
        rows=[{"cell":"abc","b":(-1.,-1.,2.,2.)},{"cell":"abc","b":(1.,1.,3.,3.)}]
        g=partitions(rows)
        self.assertEqual(g["abc"][0],[-1.,-1.,3.,3.])
        self.assertTrue(overlap(g["abc"][0],(-1.5,-1.5,-1,-1)))
    def test_xyz(self):
        for z in (0,9,14,20):
            x,y=xyz(7.43,43.74,z)
            b=tile_bbox(z,x,y)
            self.assertTrue(overlap(b,(7.43,43.74,7.43,43.74)))
    def test_digest_and_exact(self):
        poly=Polygon([(0,0),(2,0),(2,2),(0,2)],holes=[[(.5,.5),(1.5,.5),(1.5,1.5),(.5,1.5)]])
        a=("one",'{"value":1}',to_wkb(poly,byte_order=1))
        row=dict(id=a[0],props=a[1],wkb=a[2],b=poly.bounds)
        res=expected([row],(.75,.75,.9,.9))
        self.assertEqual(res["count"],1)
        self.assertEqual(res["exact_ids"],[])
        self.assertEqual(res["digest"],digest([a]))
        self.assertNotEqual(digest([a]),digest([(a[0],'{"value":"1"}',a[2])]))
    def test_stats(self):
        self.assertEqual(stats([1,2,3,4,5])["p95_ms"],5)

if __name__=="__main__":unittest.main()
