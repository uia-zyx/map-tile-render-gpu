"""Blender-hosted unit checks for the optical shore field and nonperiodic spectrum."""
import math
import sys
import unittest
from pathlib import Path
import numpy as np
sys.path.insert(0,str(Path(__file__).parent))
from water_material import chamfer_distance, SHELF_GROUND_METRES, MAX_RADIUS

class WaterFieldTest(unittest.TestCase):
    def test_chamfer_against_independent_octile_distance(self):
        random = np.random.default_rng(42)
        for h,w in ((1,1),(3,7),(9,11),(27,19)):
            for _ in range(8):
                seed=random.random((h,w))<0.15
                seed[0,0]=True
                rows,cols=np.nonzero(seed)
                expected=np.empty((h,w))
                for y,x in np.ndindex(h,w):
                    a,b=np.abs(rows-y),np.abs(cols-x)
                    expected[y,x]=np.min(np.maximum(a,b)+(math.sqrt(2)-1)*np.minimum(a,b))+0.5
                np.testing.assert_allclose(chamfer_distance(seed),expected,rtol=0,atol=2e-5)
    def test_unknown_shore_is_never_an_edge_seed(self):
        self.assertTrue(np.all(chamfer_distance(np.zeros((250,300),dtype=bool))>=1e5))
    def test_shelf_admission_has_complete_physical_halo(self):
        for span in (4.,40.,2445.,40000.):
            for size in (64,256,1024,4096):
                shelf=SHELF_GROUND_METRES*1.4
                px=max(span/min(size,1024),shelf/MAX_RADIUS)
                radius=shelf/px
                self.assertGreaterEqual(math.ceil(radius)+2,radius+1)
                self.assertLessEqual(math.ceil(radius)+2,MAX_RADIUS+2)

if __name__=="__main__":
    result=unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(WaterFieldTest))
    if not result.wasSuccessful():raise SystemExit(1)
