"""Small deterministic tests: merge/version/coverage safety. Terrain data
is synthetic only for tests; actual CI independently downloads public DSM.
"""
from pathlib import Path
import time
from unittest.mock import patch
import tempfile
import unittest
import osmium
from osmium_thematic import node_index_plan
from regional_data import checked_bbox,checked_dem_bbox,plan_terrain,dem_tiles,inspect_pbf,merge_snapshots,prepare_dem,sha256,union_bbox,required_pg_bytes,require_store_space,GIB,remaining,copy_snapshot,regular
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
    def test_regular_file_diagnostics_preserve_source(self):
        target=self.root/"source.osm.pbf"
        with self.assertRaisesRegex(FileNotFoundError,"missing"):regular(target,8)
        target.mkdir()
        with self.assertRaisesRegex(ValueError,"directory.*Docker"):regular(target,8)
        self.assertTrue(target.is_dir())
        target.rmdir();target.touch()
        with self.assertRaisesRegex(ValueError,"0 bytes"):regular(target,8)
        target.write_bytes(b"fixture")
        self.assertEqual(regular(target,7),7)
        with self.assertRaisesRegex(ValueError,"7 bytes exceeds configured limit 6 bytes"):regular(target,6)
        link=self.root/"linked.osm.pbf";link.symlink_to(target)
        with self.assertRaisesRegex(ValueError,"symbolic links"):regular(link,8)
        self.assertEqual(target.read_bytes(),b"fixture")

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
        with self.assertRaises(ValueError):checked_bbox([179,-1,-179,1])
        for wide in ([-179,-1,179,1],[0,85,1,86],[0,0,13,1]):
            self.assertEqual(checked_bbox(wide),wide)
            with self.assertRaises(ValueError):checked_dem_bbox(wide)
        with self.assertRaises(ValueError):dem_tiles([10,48,12,50],3)
        with self.assertRaises(ValueError):inspect_pbf(p,"0"*64)
    def test_wide_snapshot_and_relief_plan(self):
        path=self.root/"wide.osm.pbf"
        with osmium.SimpleWriter(str(path)) as writer:
            for i,coords in enumerate(((37.59,54.17),(51.6,54.22)),1):
                writer.add_node(Node(id=i,version=1,location=coords,tags={"place":"town","name":f"Wide test {i}"}))
        meta=inspect_pbf(path)
        self.assertAlmostEqual(meta["actual_node_bbox"][2]-meta["actual_node_bbox"][0],14.01)
        self.assertEqual(meta["counts"]["nodes"],2)
        opts={"dem_mode":"auto","copernicus_license":True,"max_tiles":16}
        effective,reason=plan_terrain(meta["region_bbox"],opts)
        self.assertEqual(effective["dem_mode"],"off")
        self.assertIn("12°",reason)
        self.assertEqual(opts["dem_mode"],"auto")
        self.assertEqual(plan_terrain([37.59,54.17,37.65,54.22],opts,True),(opts,None))
        with self.assertRaisesRegex(ValueError,"12°"):
            plan_terrain(meta["region_bbox"],opts,True)
        with self.assertRaisesRegex(ValueError,"12°"):
            plan_terrain(meta["region_bbox"],{**opts,"dem_mode":"manual"})
        self.assertEqual(plan_terrain(meta["region_bbox"],{**opts,"dem_mode":"off"})[1],None)
        effective,reason=plan_terrain([37.59,54.17,37.65,54.22],{**opts,"copernicus_license":False})
        self.assertEqual(effective["dem_mode"],"off")
        self.assertIn("licence",reason)
        effective,reason=plan_terrain([0,40,5,45],{**opts,"max_tiles":16})
        self.assertEqual(effective["dem_mode"],"off")
        self.assertIn("25",reason)

    def test_configurable_pbf_cap_and_disk_node_plan(self):
        p=self.snap("one.osm.pbf")
        with self.assertRaisesRegex(ValueError,"OSM_MAX_PBF_GIB"):
            inspect_pbf(p,max_bytes=p.stat().st_size-1)
        meta=inspect_pbf(p,max_bytes=p.stat().st_size)
        self.assertEqual(meta["max_node_id"],2)
        with self.assertRaises(ValueError):
            merge_snapshots(p,p,self.root/"limited.osm.pbf",max_bytes=1)
        self.assertEqual(node_index_plan(meta,128,GIB),("sparse_mmap_array",0))
        mode,bytes_=node_index_plan(meta,0,GIB)
        self.assertEqual(mode,"sparse_file_array")
        self.assertEqual(bytes_,meta["counts"]["nodes"]*32+64*1024**2)
        # Sparse node storage depends on count, not the highest OSM ID.
        self.assertEqual(node_index_plan({**meta,"max_node_id":15_000_000_000},0,GIB),(mode,bytes_))
        with self.assertRaisesRegex(ValueError,"flat-node budget"):
            node_index_plan({**meta,"counts":{"nodes":100_000_000}},0,GIB)
        self.assertEqual(required_pg_bytes(90*GIB,32,4),2880*GIB)
        with patch("regional_data.shutil.disk_usage") as disk:
            disk.return_value=type("Usage",(),{"free":1024})()
            self.assertEqual(require_store_space(self.root,256,512),1024)
            with self.assertRaisesRegex(ValueError,"Insufficient host store space"):
                require_store_space(self.root,600,512)
        with self.assertRaises(TimeoutError):remaining(time.monotonic()-1)
        copied=self.root/"copied.osm.pbf"
        copy_snapshot(p,copied,time.monotonic()+1)
        self.assertEqual(sha256(copied),meta["sha256"])

    def test_no_fake_dem(self):
        path=self.root/"data";path.mkdir()
        def missing(*_):raise ValueError("unavailable real DEM")
        opts={"dem_mode":"auto","copernicus_license":True,"max_tiles":1,"resolution_m":30,"contour_interval_m":20}
        with self.assertRaisesRegex(ValueError,"unavailable"):prepare_dem([10,48,10.1,48.1],path,opts,downloader=missing,size_probe=lambda *_:1)
        self.assertFalse((path/"dem.tif").exists())
        self.assertEqual(prepare_dem([10,48,10.1,48.1],path,{"dem_mode":"off"})["mode"],"off")

if __name__=="__main__":unittest.main()
