"""Offline large DEM plans, capacity checks and resumable source cache."""
from pathlib import Path
from unittest.mock import patch
import tempfile
import unittest
import sys
import hashlib

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"import"))
from regional_data import (dem_tiles,plan_terrain,acquire_dem_tiles,dem_tile_url,
                           retry_previous_tile_cap,retry_previous_dem_licence,DEM_LICENCE_NOT_ACCEPTED,DEM_RENDER_RESERVE_BYTES)

BBOX=[40.67,41.01,50.8,47.8] # 11 longitude degrees x 7 latitude degrees
SETTINGS={"dem_mode":"auto","copernicus_license":True,"max_tiles":0,"download_max_bytes":0}


class Capacity(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory()
        self.path=Path(self.temp.name)
        self.heads=[];self.downloads=[];self.validations=[]
        self.free=10*1024**3

    def tearDown(self):
        self.temp.cleanup()

    def probe(self,name,deadline):
        self.heads.append(name)
        return len(name.encode())

    def download(self,name,target,budget):
        self.downloads.append(name)
        body=name.encode()
        assert len(body)==budget
        target.write_bytes(body)
        return {"bytes":len(body),"sha256":hashlib.sha256(body).hexdigest(),
                "url":dem_tile_url(name),"etag":"synthetic","checksum_basis":"fixture"}

    def validate(self,path,maximum,coords):
        self.validations.append(coords)
        assert not path.is_symlink() and path.is_file()
        assert path.stat().st_size<=maximum

    def acquire(self,settings=None,download=None,probe=None):
        with patch("regional_data.shutil.disk_usage") as disk:
            disk.return_value=type("Usage",(),{"free":self.free})()
            return acquire_dem_tiles(BBOX,self.path/"cache",settings or SETTINGS,
                                     downloader=download or self.download,size_probe=probe or self.probe,
                                     validator=self.validate)

    def test_77_native_tiles_and_explicit_budget(self):
        cells=dem_tiles(BBOX)
        self.assertEqual(len(cells),77)
        self.assertEqual(len({name for _,_,name in cells}),77)
        effective,reason=plan_terrain(BBOX,SETTINGS)
        self.assertEqual((effective["dem_mode"],reason),("auto",None))
        limited,reason=plan_terrain(BBOX,{**SETTINGS,"max_tiles":16})
        self.assertEqual(limited["dem_mode"],"off")
        self.assertIn("77",reason)
        self.assertTrue(retry_previous_tile_cap({"mode":"off","reason":"DEM coverage needs 77 1° tiles; cap 16"},BBOX,SETTINGS))
        self.assertFalse(retry_previous_tile_cap({"mode":"off","reason":"DEM coverage needs 77 1° tiles; cap 16"},BBOX,{**SETTINGS,"dem_mode":"off"}))

    def test_explicit_licence_recovery_only_for_recorded_automatic_skip(self):
        skipped={"mode":"off","requested_mode":"auto","reason":DEM_LICENCE_NOT_ACCEPTED}
        self.assertTrue(retry_previous_dem_licence(skipped,BBOX,SETTINGS))
        self.assertFalse(retry_previous_dem_licence(skipped,BBOX,{**SETTINGS,"copernicus_license":False}))
        self.assertFalse(retry_previous_dem_licence(skipped,BBOX,{**SETTINGS,"copernicus_license":"1"}))
        self.assertFalse(retry_previous_dem_licence(skipped,BBOX,{**SETTINGS,"dem_mode":"off"}))
        self.assertFalse(retry_previous_dem_licence(skipped,BBOX,{**SETTINGS,"max_tiles":16}))
        self.assertFalse(retry_previous_dem_licence(skipped,[0,0,13,1],SETTINGS))
        self.assertFalse(retry_previous_dem_licence({**skipped,"requested_mode":"off"},BBOX,SETTINGS))
        self.assertFalse(retry_previous_dem_licence({**skipped,"reason":"explicitly disabled by operator"},BBOX,SETTINGS))
        self.assertFalse(retry_previous_dem_licence({**skipped,"mode":"auto"},BBOX,SETTINGS))
        self.assertEqual(plan_terrain(BBOX,{**SETTINGS,"copernicus_license":False})[1],DEM_LICENCE_NOT_ACCEPTED)

    def test_actual_size_and_disk_preflight_no_partial(self):
        self.free=DEM_RENDER_RESERVE_BYTES+1
        with self.assertRaisesRegex(ValueError,"Insufficient host store space"):
            self.acquire()
        self.assertEqual(len(self.heads),77)
        self.assertEqual(self.downloads,[])
        self.free=10*1024**3
        with self.assertRaisesRegex(ValueError,"explicit DEM_DOWNLOAD_MAX_GIB"):
            self.acquire({**SETTINGS,"download_max_bytes":1})
        self.assertEqual(self.downloads,[])

    def test_cache_survives_interrupted_generation(self):
        def fail(name,target,budget):
            if len(self.downloads)==5:
                target.write_bytes(b"incomplete")
                raise ValueError("fixture interrupted")
            return self.download(name,target,budget)
        with self.assertRaisesRegex(ValueError,"interrupted"):
            self.acquire(download=fail)
        self.assertEqual(len(self.downloads),5)
        self.assertEqual(len(list((self.path/"cache").iterdir())),5)
        self.heads.clear();self.downloads.clear()
        verified=self.acquire()
        self.assertEqual(len(verified),77)
        self.assertEqual(len(self.heads),72);self.assertEqual(len(self.downloads),72)
        self.heads.clear();self.downloads.clear()
        offline=self.acquire()
        self.assertEqual(offline,verified)
        self.assertEqual(self.heads,[]);self.assertEqual(self.downloads,[])

    def test_corruption_stops_without_overwrite(self):
        entries=self.acquire()
        path,_=entries[0]
        path.write_bytes(b"corrupt")
        self.heads.clear();self.downloads.clear()
        with self.assertRaisesRegex(ValueError,"checksum mismatch"):
            self.acquire()
        self.assertEqual(path.read_bytes(),b"corrupt")
        self.assertEqual(self.heads,[]);self.assertEqual(self.downloads,[])

    def test_missing_metadata_fails_before_download(self):
        def probe(name,deadline):
            if len(self.heads)==5:
                raise ValueError("public source HEAD failed")
            return self.probe(name,deadline)
        with self.assertRaisesRegex(ValueError,"HEAD failed"):
            self.acquire(probe=probe)
        self.assertEqual(self.downloads,[])

    def test_size_changed_no_publish(self):
        def changed(name,target,budget):
            record=self.download(name,target,budget)
            target.write_bytes(b"other-size")
            return record
        with self.assertRaisesRegex(ValueError,"changed since preflight"):
            self.acquire(download=changed)
        self.assertEqual(list((self.path/"cache").iterdir()),[])


if __name__=="__main__":
    unittest.main()
