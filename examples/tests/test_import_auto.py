"""Managed AUTO reconciliation: file integrity and no-clobber behavior.
Native PostGIS and actual DEM regeneration are exercised by regional CI."""
import importlib
import json
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import patch

m=importlib.import_module("import")

class Auto(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory()
        self.root=Path(self.temp.name)
        self.source=self.root/"submitted.pbf"
        self.source.write_bytes(b"fixture exact bytes")
        self.g="0123456789abcdef"
        self.folder=self.root/self.g;self.folder.mkdir()
        for kind in ("style","vector","raster"):(self.folder/kind).mkdir()
        self.snapshot={"sha256":m.sha256(self.source),"pbf_bytes":self.source.stat().st_size,
                       "replication_timestamp":None,"actual_node_bbox":[10,48,10.1,48.1]}
        self.bbox=self.snapshot["actual_node_bbox"]
        self.terrain={"mode":"off","reason":"explicitly disabled by operator","bbox":self.bbox}
        self.settings={"dem_mode":"off"}
        self.state={"generation":self.g,"snapshot":self.snapshot,"bbox":self.bbox,
                    "terrain":self.terrain,"inventory":{"relations":[],"functions":[]}}
        self.deadline=time.monotonic()+30
        m.configure_generation(self.g,self.folder,self.bbox,self.terrain)
        m.write_json(self.folder/"source.json",m.source_payload(self.snapshot,self.bbox))
        (self.folder/"source.sha256").write_text(self.snapshot["sha256"]+"\n")
        m.copy_snapshot(self.source,self.folder/"vector/source.osm.pbf")
        self.state["artifacts"]=m.artifact_records(self.folder,self.terrain,self.deadline)
        m.write_json(self.folder/"manifest.json",self.state)
        self.paths=patch.multiple(m,ROOT=self.root,SOURCE=self.source);self.paths.start()
    def tearDown(self):
        self.paths.stop();self.temp.cleanup()
    def reconcile(self,missing=None):
        m.auto_reconcile(self.folder,self.state,self.settings,None,missing,1024,0,self.deadline)
    def test_exact_missing_assets_and_no_rewrite(self):
        target=self.folder/"style/config.json"
        expected=target.read_bytes()
        untouched=(self.folder/"source.json").stat().st_mtime_ns
        self.reconcile()
        target.unlink();self.reconcile()
        self.assertEqual(target.read_bytes(),expected)
        self.assertEqual((self.folder/"source.json").stat().st_mtime_ns,untouched)
        self.assertEqual(m.artifact_records(self.folder,self.terrain,self.deadline),self.state["artifacts"])
    def test_corruption_and_manifest_mismatch_not_repaired(self):
        target=self.folder/"source.json";target.write_text("{}")
        with self.assertRaisesRegex(RuntimeError,"differs from manifest"):self.reconcile()
        self.assertEqual(target.read_text(),"{}")
        manifest=self.folder/"manifest.json";manifest.write_text("{}")
        with self.assertRaisesRegex(RuntimeError,"manifests differ"):m.verified_auto_state(None,self.state,self.folder)
        self.assertEqual(manifest.read_text(),"{}")
    def test_snapshot_only_exact_full_digest(self):
        target=self.folder/"vector/source.osm.pbf";target.unlink()
        source,missing=m.auto_snapshot_path(self.folder,self.snapshot,self.state,1024,self.deadline)
        self.assertEqual((source,missing),(self.source,target))
        self.reconcile(missing)
        self.assertEqual(target.read_bytes(),self.source.read_bytes())
        target.unlink()
        with self.assertRaisesRegex(RuntimeError,"not the committed full snapshot"):
            m.auto_snapshot_path(self.folder,{**self.snapshot,"sha256":"0"*64},self.state,1024,self.deadline)
        self.assertFalse(target.exists())
    def test_native_cog_is_physical_nearest_and_window_readable(self):
        from osgeo import gdal,osr
        import numpy as np
        from regional_data import native_dem_cog
        gdal.UseExceptions();srs=osr.SpatialReference();srs.ImportFromEPSG(4326)
        work=self.root/"work";data=self.root/"native";work.mkdir();data.mkdir()
        paths=[]
        # Synthetic northern/southern tiles deliberately have different
        # horizontal source sampling. No interpolation or extra elevations.
        for name,w,top,value in (("south",1024,49.,111.),("north",512,50.,222.)):
            path=self.root/(name+".tif");paths.append(str(path))
            ds=gdal.GetDriverByName("GTiff").Create(str(path),w,1024,1,gdal.GDT_Float32,options=["TILED=YES","COMPRESS=DEFLATE"])
            ds.SetProjection(srs.ExportToWkt());ds.SetGeoTransform((10.,1/w,0.,top,0.,-1/1024))
            band=ds.GetRasterBand(1);band.SetNoDataValue(-32767);band.SetUnitType("m");band.Fill(value)
            band.WriteArray(np.full((8,8),-32767,dtype=np.float32),20,20);band=None;ds=None
        with patch("regional_data.shutil.disk_usage") as disk:
            disk.return_value=type("Usage",(),{"free":1024})()
            with self.assertRaisesRegex(ValueError,"Insufficient host store space"):native_dem_cog(paths,[10,48,11,50],data,work)
        self.assertFalse((data/"dem-native.tif").exists())
        meta=native_dem_cog(paths,[10,48,11,50],data,work)
        self.assertEqual(meta["grid_size"],[1024,2048]);self.assertEqual(meta["overview_count"],1)
        self.assertEqual(meta["source_spacing_degrees"]["x"],[1/1024,1/512])
        self.assertEqual(meta["grid_spacing_degrees"],[1/1024,1/1024])
        self.assertEqual(meta["grid_bbox"],[10.,48.,11.,50.]);self.assertTrue(meta["allow_approximate_grounding"])
        # A physical COG is independent of private VRT and its sources. All
        # subsequent reads are tiny windows, including exact nodata and LOD.
        import shutil
        shutil.rmtree(work)
        for path in paths:Path(path).unlink()
        target=data/"dem-native.tif";ds=gdal.OpenEx(str(target),gdal.OF_RASTER,allowed_drivers=["GTiff"])
        self.assertEqual(ds.GetFileList(),[str(target)]);self.assertEqual(ds.GetMetadataItem("LAYOUT","IMAGE_STRUCTURE"),"COG")
        band=ds.GetRasterBand(1)
        self.assertTrue(np.all(band.ReadAsArray(100,100,4,4)==222.));self.assertTrue(np.all(band.ReadAsArray(100,1124,4,4)==111.))
        self.assertTrue(np.all(band.ReadAsArray(40,20,8,8)==-9999));self.assertTrue(np.all(band.ReadAsArray(20,1044,8,8)==-9999))
        self.assertEqual(band.GetUnitType(),"m");ov=band.GetOverview(0);self.assertLessEqual(ov.XSize*ov.YSize,1_000_000)
        self.assertTrue(np.all(ov.ReadAsArray(60,60,2,2)==222.))

    def test_native_cog_multi_block_without_overviews(self):
        from osgeo import gdal,osr
        import numpy as np
        from regional_data import native_dem_cog
        gdal.UseExceptions();srs=osr.SpatialReference();srs.ImportFromEPSG(4326)
        src=self.root/"northern-grid.tif"
        ds=gdal.GetDriverByName("GTiff").Create(str(src),2400,3600,1,gdal.GDT_Float32,options=["TILED=YES","COMPRESS=DEFLATE"])
        ds.SetProjection(srs.ExportToWkt());ds.SetGeoTransform((37-1/4800,1/2400,0,55+1/7200,0,-1/3600))
        band=ds.GetRasterBand(1);band.SetNoDataValue(-32767);band.SetUnitType("m");band.Fill(112.5);band=None;ds=None
        # First import fits one COG block; expanded region crosses a block
        # boundary but remains below the one-million-cell overview threshold.
        for i,bbox in enumerate(([37.5640837,54.1249635,37.689565,54.2525902],
                                 [37.4465023,54.1249635,37.7170181,54.3118483])):
            out=self.root/f"native-{i}";work=self.root/f"work-{i}";out.mkdir();work.mkdir()
            meta=native_dem_cog([str(src)],bbox,out,work)
            self.assertEqual(meta["overview_count"],0)
            if i:self.assertGreater(min(meta["grid_size"]),512)
            ds=gdal.Open(str(out/"dem-native.tif"));self.assertEqual(ds.GetMetadataItem("LAYOUT","IMAGE_STRUCTURE"),"COG")
            band=ds.GetRasterBand(1);self.assertEqual(band.GetOverviewCount(),0)
            self.assertTrue(np.all(band.ReadAsArray(40,40,4,4)==112.5));band=None;ds=None

    def test_mixed_glo30_glo90_generation_retains_resolution_and_real_values(self):
        from osgeo import gdal,osr
        from regional_data import prepare_dem,DEMObjectMissing,dem_tile_url,sha256
        gdal.UseExceptions();srs=osr.SpatialReference();srs.ImportFromEPSG(4326)
        source=self.root/"mixed-inputs";source.mkdir();out=self.root/"mixed-output";out.mkdir()
        p30="Copernicus_DSM_COG_10_N40_00_E044_00_DEM";p90="Copernicus_DSM_COG_30_N40_00_E043_00_DEM"
        unavailable=p90.replace("_COG_30_","_COG_10_")
        for name,n,west,value in ((p30,3600,44.,222.),(p90,1200,43.,111.)):
            ds=gdal.GetDriverByName("GTiff").Create(str(source/(name+".tif")),n,n,1,gdal.GDT_Float32,options=["TILED=YES","COMPRESS=DEFLATE"])
            step=1/n;ds.SetProjection(srs.ExportToWkt());ds.SetGeoTransform((west-step/2,step,0.,41.+step/2,0.,-step));band=ds.GetRasterBand(1);band.SetNoDataValue(-32767);band.SetUnitType("m");band.Fill(value);band=None;ds=None
        heads=[];gets=[]
        def size(name,deadline):
            heads.append(name)
            if name==unavailable:raise DEMObjectMissing("fixture HTTP404")
            return (source/(name+".tif")).stat().st_size
        def download(name,target,budget):
            self.assertEqual(len(heads),3);gets.append(name)
            import shutil
            shutil.copyfile(source/(name+".tif"),target)
            return {"url":dem_tile_url(name),"bytes":target.stat().st_size,"sha256":sha256(target),"checksum_basis":"synthetic fixture only"}
        opts={"dem_mode":"auto","copernicus_license":True,"max_tiles":0,"download_max_bytes":0,"resolution_m":30,"contour_interval_m":20}
        terrain=prepare_dem([43.95,40.1,44.05,40.2],out,opts,downloader=download,size_probe=size)
        self.assertEqual(gets,[p90,p30]);self.assertEqual(terrain["source_resolution_summary"]["nominal_resolution_m"],[30,90])
        self.assertEqual(terrain["source_resolution_summary"]["glo90_tiles"],1);self.assertEqual(terrain["source_resolution_summary"]["glo30_tiles"],1)
        self.assertEqual(terrain["resolution_m"],30);self.assertEqual(terrain["native_terrain"]["grid_spacing_degrees"],[1/3600,1/3600])
        ds=gdal.Open(str(out/"dem-native.tif"));gt=ds.GetGeoTransform();band=ds.GetRasterBand(1)
        for lon,value in ((43.97,111.),(44.03,222.)):
            x=int((lon-gt[0])/gt[1]);y=int((40.15-gt[3])/gt[5]);self.assertEqual(float(band.ReadAsArray(x,y,1,1)[0,0]),value)
        ds=None

    def test_complete_contours_larger_than_old_json_cap_and_repair(self):
        import math,struct
        import numpy as np
        from osgeo import gdal,osr,ogr
        from contour_store import contour_source_rows,CHUNK_POINTS
        from regional_data import contours_from_dem,CONTOUR_STORAGE,CONTOUR_FILE_MAX_BYTES
        gdal.UseExceptions();ogr.UseExceptions()
        # Synthetic rolling terrain, actual GDAL contour algorithms, >16MiB
        # even in compact binary format; no external data required.
        self.deadline=time.monotonic()+120
        dem=self.folder/"raster/dem.tif"
        dataset=gdal.GetDriverByName("GTiff").Create(str(dem),1024,1024,1,gdal.GDT_Float32,options=["COMPRESS=DEFLATE"])
        srs=osr.SpatialReference();srs.ImportFromEPSG(32632);dataset.SetProjection(srs.ExportToWkt());dataset.SetGeoTransform((450000,210,0,5000000,0,-210))
        y,x=np.indices((1024,1024));band=dataset.GetRasterBand(1);band.SetNoDataValue(-9999);band.SetUnitType("m");band.WriteArray((850+800*np.sin(x/12)+150*np.sin(y/15)).astype("float32"));band=dataset=None
        vector=self.folder/"vector"
        counts=contours_from_dem(dem,vector,20,deadline=self.deadline)
        target=vector/"contours.fgb";self.assertGreater(target.stat().st_size,16*1024**2)
        self.assertGreater(counts["contours"],1000)
        ds=ogr.Open(str(target));layer=ds.GetLayer()
        originals={f.GetField("ID"):(f.GetField("ELEV"),f.GetGeometryRef().GetPointCount()) for f in layer}
        layer=ds=None
        verified={};previous=None;parts=0
        for id,part,elevation,wkb in contour_source_rows(target,self.deadline):
            order,kind,srid,n=struct.unpack_from("<BIII",wkb)
            self.assertEqual((order,kind,srid),(1,0x20000002,3857));self.assertGreaterEqual(n,2);self.assertLessEqual(n,CHUNK_POINTS)
            start=struct.unpack_from("<dd",wkb,13);end=struct.unpack_from("<dd",wkb,13+(n-1)*16)
            self.assertTrue(all(math.isfinite(v) for v in start+end))
            self.assertEqual(elevation,originals[id][0])
            if part:
                self.assertEqual(previous,(id,part-1,start));verified[id]+=n-1
            else:
                self.assertNotIn(id,verified);verified[id]=n
            previous=(id,part,end);parts+=1
        self.assertEqual(verified,{id:n for id,(_,n) in originals.items()});self.assertGreater(parts,counts["contours"])
        terrain={"mode":"manual","bbox":self.bbox,"target_epsg":32632,"resolution_m":210,"requested_resolution_m":210,
                 "contour_interval_m":20,"contour_counts":counts,"contour_storage":CONTOUR_STORAGE,"height_samples":1,"sources":[{"attribution":"synthetic fixture"}]}
        self.state["terrain"]=terrain
        (self.folder/"raster/relief.tif").write_bytes(b"fixture")
        (vector/"heights.geojson").write_text('{"type":"FeatureCollection","features":[]}')
        m.configure_generation(self.g,self.folder,self.bbox,terrain)
        config=json.loads((self.folder/"style/config.json").read_text())
        layer=next(l for l in config["layers"] if l["id"]=="contours")
        self.assertEqual(layer["kind"],"postgis");self.assertNotIn("path",layer)
        tables=config["catalog"]["sources"][1]["tables"];self.assertEqual(tables[0]["schema"],m.schemas(self.g)[2])
        self.assertEqual(m.artifact_paths(terrain)["vector/contours.fgb"],CONTOUR_FILE_MAX_BYTES)
        self.state["artifacts"]=m.artifact_records(self.folder,terrain,self.deadline)
        digest=m.sha256(target);target.unlink()
        self.reconcile()
        self.assertEqual(m.sha256(target),digest)
        self.assertEqual(self.state["artifacts"],m.artifact_records(self.folder,terrain,self.deadline))
        print("Verified complete dense FGB and exact repair:",counts,parts,target.stat().st_size)
    def test_legacy_contours_remain_geojson_and_repair_exactly(self):
        import numpy as np
        from osgeo import gdal,osr
        from regional_data import contours_from_dem,LEGACY_CONTOUR_STORAGE
        gdal.UseExceptions()
        dem=self.folder/"raster/dem.tif"
        dataset=gdal.GetDriverByName("GTiff").Create(str(dem),32,32,1,gdal.GDT_Float32)
        srs=osr.SpatialReference();srs.ImportFromEPSG(32632);dataset.SetProjection(srs.ExportToWkt());dataset.SetGeoTransform((450000,30,0,5000000,0,-30))
        band=dataset.GetRasterBand(1);band.SetNoDataValue(-9999);band.SetUnitType("m");band.WriteArray(np.indices((32,32))[0].astype("float32")*10);band=dataset=None
        vector=self.folder/"vector"
        counts=contours_from_dem(dem,vector,20,LEGACY_CONTOUR_STORAGE)
        terrain={"mode":"manual","bbox":self.bbox,"target_epsg":32632,"resolution_m":30,"requested_resolution_m":30,
                 "contour_interval_m":20,"contour_counts":counts,"height_samples":1,"sources":[{"attribution":"legacy synthetic fixture"}]}
        self.state["terrain"]=terrain
        (self.folder/"raster/relief.tif").write_bytes(b"fixture")
        (vector/"heights.geojson").write_text('{"type":"FeatureCollection","features":[]}')
        m.configure_generation(self.g,self.folder,self.bbox,terrain)
        config=json.loads((self.folder/"style/config.json").read_text())
        layer=next(l for l in config["layers"] if l["id"]=="contours")
        self.assertEqual((layer["kind"],layer["path"]),("geojson","../vector/contours.geojson"))
        self.assertEqual(len(config["catalog"]["sources"]),1)
        self.state["artifacts"]=m.artifact_records(self.folder,terrain,self.deadline)
        target=vector/"contours.geojson";old=target.read_bytes();target.unlink()
        self.reconcile()
        self.assertEqual(target.read_bytes(),old);self.assertFalse((vector/"contours.fgb").exists())
    def test_native_registry_ledger_and_exact_missing_artifact_repair(self):
        terrain={"mode":"auto","bbox":self.bbox,"target_epsg":32632,"resolution_m":120,"requested_resolution_m":30,
                 "contour_interval_m":20,"contour_counts":{},"height_samples":1,"sources":[],
                 "native_terrain":{"path":"raster/dem-native.tif","grid_size":[900,900],"source_sampling":"nearest","allow_approximate_grounding":True}}
        self.state["terrain"]=terrain
        for name in ("dem.tif","relief.tif","dem-native.tif"):(self.folder/"raster"/name).write_bytes(("fixture:"+name).encode())
        (self.folder/"vector/heights.geojson").write_text('{"type":"FeatureCollection","features":[]}')
        m.configure_generation(self.g,self.folder,self.bbox,terrain)
        registry=json.loads((self.folder/"dem-registry.json").read_text());self.assertEqual(registry,[{"id":"regional-dem","title":"Copernicus GLO-30 · исходная DSM","path":"raster/dem-native.tif","target_epsg":32632,"units":"metres","surface_kind":"dsm","allow_approximate_grounding":True,"vertical_datum":"EGM2008"}])
        old={k:v for k,v in terrain.items() if k!="native_terrain"}
        self.assertNotIn("raster/dem-native.tif",m.artifact_paths(old));self.assertIn("raster/dem-native.tif",m.artifact_paths(terrain))
        prior=self.root/"legacy-terrain";prior.mkdir()
        for kind in ("style","raster","vector"):(prior/kind).mkdir()
        m.configure_generation(self.g,prior,self.bbox,old)
        self.assertEqual(json.loads((prior/"dem-registry.json").read_text()),[{"id":"regional-dem","title":"Рельеф региона","path":"raster/dem.tif","target_epsg":32632}])

        with self.assertRaisesRegex(RuntimeError,"native DEM provenance"):m.artifact_paths({**terrain,"native_terrain":{"path":"../arbitrary.vrt"}})
        self.state["artifacts"]=m.artifact_records(self.folder,terrain,self.deadline)
        target=self.folder/"raster/dem-native.tif";before=target.read_bytes();target.unlink()
        dem=self.folder/"raster/dem.tif";old_mtime=dem.stat().st_mtime_ns
        def regenerate(bbox,data,settings,manual,**kw):
            self.assertTrue(kw["make_native"]);(data/"dem-native.tif").write_bytes(before)
            return {k:v for k,v in terrain.items() if k!="bbox"}
        with patch.object(m,"prepare_dem",side_effect=regenerate):self.reconcile()
        self.assertEqual(target.read_bytes(),before);self.assertEqual(dem.stat().st_mtime_ns,old_mtime)
        self.assertEqual(m.artifact_records(self.folder,terrain,self.deadline),self.state["artifacts"])

    def test_legacy_provenance_checked(self):
        del self.state["artifacts"]
        target=self.folder/"source.sha256";target.unlink();self.reconcile()
        self.assertEqual(target.read_text().strip(),self.snapshot["sha256"])
        target.write_text("0"*64)
        with self.assertRaisesRegex(RuntimeError,"legacy source digest mismatch"):self.reconcile()
        self.assertEqual(target.read_text(),"0"*64)

if __name__=="__main__":unittest.main()
