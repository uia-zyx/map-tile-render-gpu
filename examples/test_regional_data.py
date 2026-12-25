"""Small deterministic tests: merge/version/coverage safety. Terrain data
is synthetic only for tests; actual CI independently downloads public DSM.
"""
from pathlib import Path
import tempfile
import unittest
import osmium
from regional_data import checked_bbox,dem_tiles,inspect_pbf,merge_snapshots,prepare_dem,sha256,union_bbox
from osmium.osm.mutable import Node

class Data(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory()
        self.root=Path(self.temp.name)
    def tearDown(self):self.temp.cleanup()
    def snap(self,name,first_version=1,label="one",ids=(1,2)):
        path=self.root/name
        with osmium.SimpleWriter(str(path)) as writer:
            for i,k in enumerate(ids):
                writer.add_node(Node(id=k,version=first_version if k==1 else 1,location=(10+i*.001,48+i*.001),tags={"name":label} if k==1 else {}))
        return path
    def test_equal_and_newer(self):
        a=self.snap("a.osm.pbf")
        same=self.snap("same.osm.pbf")
        merged=self.root/"same-merged.osm.pbf"
        self.assertEqual(merge_snapshots(a,same,merged)["same_version_identical"],2)
        b=self.snap("b.osm.pbf",2,"new")
        merged=self.root/"new-merged.osm.pbf"
        self.assertEqual(merge_snapshots(a,b,merged)["newer_version"],1)
        self.assertEqual(inspect_pbf(merged)["counts"]["nodes"],2)
        stream=iter(osmium.FileProcessor(str(merged)))
        self.assertEqual(next(stream).version,2)
    def test_conflict(self):
        a=self.snap("a.osm.pbf")
        b=self.snap("b.osm.pbf",1,"conflict")
        with self.assertRaisesRegex(ValueError,"Conflicting same-version"):merge_snapshots(a,b,self.root/"conflict.osm.pbf")
    def test_extents_and_caps(self):
        p=self.snap("one.osm.pbf")
        meta=inspect_pbf(p,sha256(p))
        self.assertTrue(meta["expected_sha256_verified"])
        self.assertEqual(meta["bbox_basis"],"osmium actual node extent (header absent)")
        self.assertEqual(dem_tiles([10,48,11,49],1),[(48,10,"Copernicus_DSM_COG_10_N48_00_E010_00_DEM")])
        self.assertEqual(union_bbox([10,48,11,49],[11,48,12,50]),[10,48,12,50])
        for bad in ([179,-1,-179,1],[-179,-1,179,1],[0,85,1,86],[0,0,13,1]):
            with self.assertRaises(ValueError):checked_bbox(bad)
        with self.assertRaises(ValueError):dem_tiles([10,48,12,50],3)
        with self.assertRaises(ValueError):inspect_pbf(p,"0"*64)
    def test_no_fake_dem(self):
        path=self.root/"data";path.mkdir()
        def missing(*_):raise ValueError("unavailable real DEM")
        opts={"dem_mode":"auto","copernicus_license":True,"max_tiles":1,"resolution_m":30,"contour_interval_m":20}
        with self.assertRaisesRegex(ValueError,"unavailable"):prepare_dem([10,48,10.1,48.1],path,opts,downloader=missing)
        self.assertFalse((path/"dem.tif").exists())
        self.assertEqual(prepare_dem([10,48,10.1,48.1],path,{"dem_mode":"off"})["mode"],"off")

if __name__=="__main__":unittest.main()
