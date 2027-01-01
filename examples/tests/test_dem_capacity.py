"""Offline large DEM plans, capacity checks and resumable source cache."""
from pathlib import Path
from unittest.mock import patch, MagicMock
import tempfile
import unittest
import sys
import hashlib

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"import"))
from regional_data import (dem_tiles,plan_terrain,acquire_dem_tiles,dem_tile_url,
                           retry_previous_tile_cap,retry_previous_dem_licence,DEM_LICENCE_NOT_ACCEPTED,DEM_RENDER_RESERVE_BYTES,
                           DEMObjectMissing,dem_tile_size,glo90_key,fallback_provenance,download_tile)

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

    def test_only_confirmed_missing_primary_falls_back_and_reuses_native_cache(self):
        primary=dem_tiles(BBOX)[0][2];fallback=glo90_key(primary)
        def probe(name,deadline):
            if name==primary:self.heads.append(name);raise DEMObjectMissing("fixture HTTP404")
            return self.probe(name,deadline)
        def download(name,target,budget):
            # All 77 primary and one alternate HEAD plans precede any GET.
            self.assertEqual(len(self.heads),78)
            return self.download(name,target,budget)
        result=self.acquire(probe=probe,download=download)
        self.assertEqual(len(result),77);self.assertEqual(len(self.downloads),77)
        self.assertIn(fallback,self.downloads);self.assertNotIn(primary,self.downloads)
        path,record=result[0];self.assertEqual(path.parent.name,fallback)
        self.assertEqual(record["url"],dem_tile_url(fallback))
        self.assertEqual({k:record[k] for k in fallback_provenance(primary)},fallback_provenance(primary))
        self.heads.clear();self.downloads.clear()
        self.assertEqual(self.acquire(),result);self.assertFalse(self.heads);self.assertFalse(self.downloads)
        ledger=path.parent/"source.json";bad={**record,"nominal_resolution_m":30};ledger.write_text(__import__('json').dumps(bad))
        with self.assertRaisesRegex(ValueError,"fallback provenance"):self.acquire()
        self.assertEqual(path.read_bytes(),fallback.encode())

    def test_absence_from_both_public_products_aborts_all_gets(self):
        primary=dem_tiles(BBOX)[6][2];fallback=glo90_key(primary)
        def probe(name,deadline):
            self.heads.append(name)
            if name in (primary,fallback):raise DEMObjectMissing("fixture HTTP404")
            return len(name.encode())
        with self.assertRaisesRegex(ValueError,"both GLO-30 and GLO-90.*no partial"):self.acquire(probe=probe)
        self.assertIn(fallback,self.heads);self.assertFalse(self.downloads)
        self.assertEqual(list((self.path/"cache").iterdir()),[])

    def test_http_status_not_network_or_access_error_controls_fallback(self):
        import urllib.error
        name=dem_tiles(BBOX)[0][2]
        for code in (404,403,429,500,302):
            with patch("regional_data.urllib.request.build_opener") as opener:
                opener.return_value.open.side_effect=urllib.error.HTTPError(dem_tile_url(name),code,"fixture",None,None)
                with self.assertRaises(DEMObjectMissing if code==404 else ValueError) as error:dem_tile_size(name)
                self.assertEqual(isinstance(error.exception,DEMObjectMissing),code==404)
        with patch("regional_data.urllib.request.build_opener") as opener:
            opener.return_value.open.side_effect=TimeoutError("fixture")
            with self.assertRaises(ValueError) as error:dem_tile_size(name)
            self.assertNotIsInstance(error.exception,DEMObjectMissing)
        with self.assertRaisesRegex(ValueError,"licence"):self.acquire({**SETTINGS,"copernicus_license":False})
        self.assertFalse(self.heads);self.assertFalse(self.downloads)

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

    def streamed_download(self, chunks, deadline=600, length=None):
        target=self.path/"download.tif"
        body=b"".join(chunk for chunk in chunks if isinstance(chunk,bytes))
        length=len(body) if length is None else length
        response=MagicMock()
        response.headers={"Content-Length":str(length),"ETag":"fixture"}
        clock=[0]
        stream=iter(chunks)
        def read1(maximum):
            clock[0]+=20 # active network progress before each 30s read timeout
            value=next(stream,b"")
            if isinstance(value,Exception):raise value
            self.assertLessEqual(len(value),maximum)
            return value
        response.read1.side_effect=read1
        response.read.side_effect=AssertionError("Must not block on a full 1MiB")
        with patch("regional_data.time.monotonic",side_effect=lambda:clock[0]), \
                patch("regional_data.urllib.request.build_opener") as opener, \
                patch("regional_data.shutil.disk_usage") as disk, \
                patch("builtins.print") as progress:
            disk.return_value=type("Usage",(),{"free":self.free})()
            opener.return_value.open.return_value.__enter__.return_value=response
            name=dem_tiles(BBOX)[0][2]
            result=download_tile(name,target,length,deadline)
            self.assertEqual(opener.return_value.open.call_args.kwargs["timeout"],min(30,deadline))
            self.assertEqual(target.read_bytes(),body)
            self.assertEqual(result["bytes"],len(body))
            self.assertEqual(result["sha256"],hashlib.sha256(body).hexdigest())
            self.assertGreater(progress.call_count,0)
        return clock[0],result

    def test_slow_stream_advancing_past_previous_180_second_limit(self):
        elapsed,_=self.streamed_download([b"a"*8192]*12)
        self.assertGreater(elapsed,180)

    def test_stream_stall_and_whole_job_deadline_delete_only_partial(self):
        import urllib.error
        target=self.path/"download.tif"
        for chunks,deadline,error,message in [
            ([b"a",TimeoutError("fixture inactive")],600,ValueError,"network timeout"),
            ([b"a",urllib.error.URLError(TimeoutError("fixture"))],600,ValueError,"network timeout"),
            ([b"a"]*12,181,TimeoutError,"configured wall-clock budget"),
            ([b"a"],600,ValueError,"unavailable or invalid"),
        ]:
            with self.assertRaisesRegex(error,message):
                self.streamed_download(chunks,deadline,length=128)
            self.assertFalse(target.exists())

    def test_stream_never_overwrites_preexisting_file_and_checks_length(self):
        target=self.path/"download.tif";target.write_bytes(b"prior verified")
        with self.assertRaisesRegex(ValueError,"unavailable or invalid"):
            self.streamed_download([b"new"])
        self.assertEqual(target.read_bytes(),b"prior verified")
        target.unlink()
        with self.assertRaisesRegex(ValueError,"unavailable or invalid"):
            self.streamed_download([b"oversized"],length=1)
        self.assertFalse(target.exists())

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
