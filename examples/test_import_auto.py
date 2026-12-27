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
    def test_legacy_provenance_checked(self):
        del self.state["artifacts"]
        target=self.folder/"source.sha256";target.unlink();self.reconcile()
        self.assertEqual(target.read_text().strip(),self.snapshot["sha256"])
        target.write_text("0"*64)
        with self.assertRaisesRegex(RuntimeError,"legacy source digest mismatch"):self.reconcile()
        self.assertEqual(target.read_text(),"0"*64)

if __name__=="__main__":unittest.main()
