"""Run with blender -b --python-exit-code 1 --python test_forest_proxies.py."""
from pathlib import Path
import sys
import unittest
import numpy as np

sys.path.insert(0,str(Path(__file__).parent))
from forest_proxies import blocks_and_area, blocker_index, placements


def square(a,b,c,d,z=0):
    return [np.array([[a,b,z],[c,b,z],[c,d,z]],dtype=float),
            np.array([[a,b,z],[c,d,z],[a,d,z]],dtype=float)]


def collect(triangles, origin, blockers=()):
    origin=np.asarray(origin,dtype=float)
    blocks,_=blocks_and_area(iter(triangles),origin,7,10000)
    conflict=blocker_index(iter(blockers),blocks,origin,7)
    output={}
    excluded=0
    for xyz,species,height,yaw,n in placements(blocks,origin,7,1,conflict):
        excluded+=n
        for p,s,h,y in zip(xyz,species,height,yaw):
            key=tuple(np.round(p[:2]+origin,6))
            assert key not in output
            output[key]=(round(p[2],6),int(s),round(h,6),round(y,6))
    return output,excluded


class PlacementTest(unittest.TestCase):
    def test_exact_forest_hole_and_dedup(self):
        # Four strips form a forest with a real hole (not its bounding box).
        forest=square(-70,-70,70,-14)+square(-70,14,70,70)+square(-70,-14,-14,14)+square(14,-14,70,14)
        one,_=collect(forest,[0,0])
        repeated,_=collect(forest+forest,[0,0])
        self.assertEqual(one,repeated)
        self.assertGreater(len(one),350)
        self.assertFalse(any(-14<x<14 and -14<y<14 for x,y in one))

    def test_shifted_view_and_slope(self):
        tri=square(-70,-70,70,70)
        for t in tri:t[:,2]=t[:,0]*.1+t[:,1]*.03
        a,_=collect(tri,[112000,200000])
        offset=np.array([140.,-93.,0.])
        b,_=collect([t-offset for t in tri],[112140,199907])
        self.assertEqual(a,b)
        self.assertTrue(any(abs(v[0])>2 for v in a.values()))

    def test_mapped_conflict(self):
        forest=square(-70,-70,70,70)
        a,_=collect(forest,[0,0])
        b,n=collect(forest,[0,0],square(-14,-14,14,14,9))
        self.assertEqual(len(a)-len(b),n)
        self.assertEqual(n,16)
        self.assertFalse(any(-14<x<14 and -14<y<14 for x,y in b))


if __name__=="__main__":
    result=unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(PlacementTest))
    if not result.wasSuccessful():raise SystemExit(1)
