"""One-shot bootstrap unit tests, no network/DB/Docker dependencies."""
import importlib.util
import hashlib
import base64
import json
import os
from pathlib import Path
import tempfile
import subprocess
import types
import unittest
from unittest.mock import patch, Mock

FAKE_IMPORTER=types.ModuleType("import")
FAKE_STORE=types.ModuleType("example_store")
FAKE_STORE.DEFAULT_NAME="north-caucasus-fed-district-261229.osm.pbf"
FAKE_STORE.prepare_assets=Mock(return_value={})
FAKE_IMPORTER.main=Mock()
with patch.dict("sys.modules",{"import":FAKE_IMPORTER,"example_store":FAKE_STORE}):
    spec=importlib.util.spec_from_file_location("compose_bootstrap",Path(__file__).resolve().parents[1]/"import"/"compose_bootstrap.py")
    bootstrap=importlib.util.module_from_spec(spec);spec.loader.exec_module(bootstrap)

class TestBootstrap(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root=Path(self.temp.name)
        self.env=patch.dict(os.environ,{},clear=True);self.env.start();self.addCleanup(self.env.stop)
        self.path=patch.object(bootstrap,"INPUT_DIR",self.root);self.path.start();self.addCleanup(self.path.stop)
        self.history=patch.object(bootstrap,"reactivate_previous",return_value=None);self.reactivate=self.history.start();self.addCleanup(self.history.stop)
        FAKE_IMPORTER.main.reset_mock()
        FAKE_STORE.prepare_assets.reset_mock()

    def test_recovery_renderer_keeps_project_directory_and_rotates_data_epoch(self):
        # Execute the real entrypoint with only absolute container paths
        # redirected into a fixture; never start the renderer itself.
        g="b"*16;old="a"*16;digest="f"*64
        generations=self.root/"generations";folder=generations/g
        (folder/"style").mkdir(parents=True)
        (generations/"active").write_text(g)
        (folder/"source.sha256").write_text(digest)
        (folder/"source.json").write_text(json.dumps({"sha256":digest}))
        (folder/"dem-registry.json").write_text("[]")
        (folder/"style"/"config.json").write_text('{"layers":[1]}')
        manifest={"generation":g,"snapshot":{"sha256":digest},"terrain":{"mode":"auto"},"dem_recovery_from":old,"example_project_scope":old}
        m=folder/"manifest.json";m.write_text(json.dumps(manifest))
        project_base=self.root/"projects";edited=project_base/".regions"/old/"edited-project.json"
        edited.parent.mkdir(parents=True);edited.write_text("user settings")
        stub=self.root/"map-entrypoint";stub.write_text('#!/bin/sh\nprintf "%s\\n%s\\n%s\\n" "$MAP_PROJECTS_DIR" "$MAP_SOURCE_REVISION" "$MAP_TEGOLA_REGIONAL_EXPORT_SCOPE"\n');stub.chmod(0o755)
        actual=Path(__file__).resolve().parents[1]/"scripts"/"renderer-entrypoint.sh"
        redirected=actual.read_text().replace("/generations",str(generations)).replace("/usr/local/bin/map-entrypoint",str(stub))
        script=self.root/"renderer.sh";script.write_text(redirected)
        env={**os.environ,"MAP_PROJECTS_DIR":str(project_base)}
        result=subprocess.run(["sh",str(script)],env=env,capture_output=True,text=True,check=True)
        self.assertEqual(result.stdout.strip().splitlines(),[str(edited.parent),"regional-"+g,old])
        self.assertEqual(edited.read_text(),"user settings")
        self.assertFalse((project_base/".regions"/g).exists())
        m.write_text(json.dumps({**manifest,"dem_recovery_from":"c"*16}))
        result=subprocess.run(["sh",str(script)],env=env,capture_output=True,text=True)
        self.assertNotEqual(result.returncode,0)
        self.assertIn("invalid regional project scope",result.stderr)
        m.write_text(json.dumps({k:v for k,v in manifest.items() if k not in {"dem_recovery_from","example_project_scope"}}))
        result=subprocess.run(["sh",str(script)],env=env,capture_output=True,text=True,check=True)
        self.assertEqual(result.stdout.splitlines()[0],str(project_base))

    def test_existing_generation_never_reads_or_downloads_pbf(self):
        with patch.object(bootstrap,"committed_generation",return_value="a"*16),patch.object(bootstrap,"prepare_input",side_effect=AssertionError("PBF touched")) as source:
            os.environ["IMPORT_MODE"]="replace"   # default startup isn't destructive
            os.environ["MAP_PBF_FILE"]="missing.osm.pbf"
            bootstrap.main([])
            source.assert_not_called();FAKE_IMPORTER.main.assert_not_called()
            FAKE_STORE.prepare_assets.assert_called_once()

    def test_fresh_startup_sets_first_only_guard_and_verifies_after_import(self):
        chosen=self.root/"fixture.osm.pbf"
        chosen.write_bytes(b"fixture")
        with patch.object(bootstrap,"committed_generation",side_effect=[None,"b"*16]) as state,patch.object(bootstrap,"prepare_input",return_value=chosen) as source,patch.object(bootstrap,"remember_input") as remember:
            bootstrap.main([])
            source.assert_called_once_with(allow_download=True)
            self.assertEqual(os.environ["RMS_BOOTSTRAP_FIRST_ONLY"],"1")
            self.assertEqual(os.environ["IMPORT_MODE"],"auto")
            self.assertEqual(FAKE_IMPORTER.SOURCE,chosen)
            self.assertEqual(state.call_count,2);FAKE_IMPORTER.main.assert_called_once()
            remember.assert_called_once()

    def test_manual_requires_existing_file_and_does_not_apply_first_only_guard(self):
        os.environ["RMS_BOOTSTRAP_FIRST_ONLY"]="1"
        os.environ["IMPORT_MODE"]="append"
        (self.root/"custom.osm.pbf").write_bytes(b"fixture")
        with patch.object(bootstrap,"committed_generation",side_effect=["a"*16,"b"*16]),patch.object(bootstrap,"prepare_input",return_value=self.root/"custom.osm.pbf") as source:
            bootstrap.main(["manual"])
            source.assert_called_once_with(allow_download=False)
            self.assertNotIn("RMS_BOOTSTRAP_FIRST_ONLY",os.environ)
            self.assertEqual(os.environ["IMPORT_MODE"],"append")

    def _active(self,content=b"old"):
        folder=self.root/"active-data"
        folder.mkdir()
        (folder/"source.sha256").write_text(hashlib.sha256(content).hexdigest())
        fake=patch.object(FAKE_IMPORTER,"generation_path",return_value=folder,create=True);fake.start();self.addCleanup(fake.stop)
        for k,v in {"MAX_PBF_GIB":1024,"GIB":2**30,"DEFAULT_JOB_SECS":10800,"MAX_JOB_SECS":86400,
                    "bounded_int":lambda v,*_:int(v),"regular":lambda p,_:p.stat().st_size,
                    "sha256":lambda p,_:hashlib.sha256(p.read_bytes()).hexdigest()}.items():
            fake=patch.object(FAKE_IMPORTER,k,v,create=True);fake.start();self.addCleanup(fake.stop)
        return folder

    def _relief_recovery_fixture(self, terrain=None, extra=None):
        folder=self._active()
        settings={"dem_mode":"auto","copernicus_license":True,"max_tiles":0,"download_max_bytes":0}
        digest=(folder/"source.sha256").read_text()
        source=folder/"source.osm.pbf";source.write_bytes(b"old")
        state={"generation":"a"*16,"terrain":terrain or {"mode":"off","requested_mode":"auto","reason":"licence skip"},"bbox":[1,2,3,4],"inputs":[{"sha256":digest}],"snapshot":{"sha256":digest},"settings":{**settings,"copernicus_license":False},**(extra or {})}
        (folder/"manifest.json").write_text(json.dumps(state))
        os.environ["DEM_ACCEPT_COPERNICUS_LICENSE"]="1"
        for k,v in {"settings_from_env":Mock(return_value=("auto",None,settings)),"retry_previous_dem_licence":Mock(side_effect=lambda t,*_:t.get("reason")=="licence skip"),"retry_previous_tile_cap":Mock(return_value=False),"snapshot_path":Mock(return_value=source)}.items():
            pa=patch.object(FAKE_IMPORTER,k,v,create=True);pa.start();self.addCleanup(pa.stop)
        return source

    def test_auto_relief_retry_from_committed_pbf_without_download(self):
        source=self._relief_recovery_fixture(extra={"bbox_basis":"explicit REGION_BBOX"})
        def stage():
            self.assertEqual(FAKE_IMPORTER.SOURCE,source)
            self.assertEqual(os.environ["RMS_BOOTSTRAP_EXPECTED_GENERATION"],"a"*16)
            self.assertEqual(os.environ["RMS_BOOTSTRAP_DEM_RECOVERY"],"1")
            self.assertEqual(os.environ["REGION_BBOX"],"1,2,3,4")
        with patch.object(bootstrap,"committed_generation",side_effect=["a"*16,"b"*16]),patch.object(bootstrap,"prepare_input",side_effect=AssertionError("unexpected PBF download")),patch.object(FAKE_IMPORTER,"main",side_effect=stage) as importer:
            bootstrap.main([])
            importer.assert_called_once()
            self.assertNotIn("REGION_BBOX",os.environ)
            self.assertNotIn("RMS_BOOTSTRAP_DEM_RECOVERY",os.environ)

    def test_auto_relief_network_error_keeps_vector_generation(self):
        self._relief_recovery_fixture()
        with patch.object(bootstrap,"committed_generation",side_effect=["a"*16,"a"*16]),patch.object(FAKE_IMPORTER,"main",side_effect=TimeoutError("DEM failed")) as importer:
            bootstrap.main([])
            importer.assert_called_once()
        self.assertNotIn("RMS_BOOTSTRAP_DEM_RECOVERY",os.environ)

    def test_auto_relief_respects_opt_out_and_explicit_off(self):
        self._relief_recovery_fixture()
        with patch.object(bootstrap,"committed_generation",return_value="a"*16):
            os.environ["DEM_ACCEPT_COPERNICUS_LICENSE"]="0";bootstrap.main([])
            os.environ["DEM_ACCEPT_COPERNICUS_LICENSE"]="1";os.environ["DEM_MODE"]="off";bootstrap.main([])
        FAKE_IMPORTER.main.assert_not_called()

    def test_auto_relief_never_recovers_explicitly_disabled_generation(self):
        self._relief_recovery_fixture({"mode":"off","reason":"explicitly disabled by operator"})
        with patch.object(bootstrap,"committed_generation",return_value="a"*16):bootstrap.main([])
        FAKE_IMPORTER.main.assert_not_called()

    def test_auto_relief_does_not_change_multi_source_history(self):
        self._relief_recovery_fixture(extra={"inputs":[{"sha256":"a"*64},{"sha256":"b"*64}]})
        with patch.object(bootstrap,"committed_generation",return_value="a"*16):bootstrap.main([])
        FAKE_IMPORTER.main.assert_not_called()

    def test_explicit_selected_file_change_is_guarded_replacement(self):
        self._active()
        chosen=self.root/"new-region.osm.pbf";chosen.write_bytes(b"new")
        os.environ["MAP_PBF_FILE"]=chosen.name
        with patch.object(bootstrap,"committed_generation",side_effect=["a"*16,"b"*16]),patch.object(bootstrap,"remember_input") as remember:
            bootstrap.main([])
            self.assertEqual(os.environ["RMS_BOOTSTRAP_EXPECTED_GENERATION"],"a"*16)
            self.assertNotIn("RMS_BOOTSTRAP_FIRST_ONLY",os.environ)
            self.assertEqual(os.environ["OSM_SHA256"],hashlib.sha256(b"new").hexdigest())
            self.assertEqual(os.environ["IMPORT_MODE"],"auto")
            self.assertEqual(FAKE_IMPORTER.SOURCE,chosen)
            FAKE_IMPORTER.main.assert_called_once();remember.assert_called_once()

    def test_same_digest_under_new_filename_is_not_reimported(self):
        folder=self._active()
        chosen=self.root/"renamed.osm.pbf";chosen.write_bytes(b"old")
        os.environ["MAP_PBF_FILE"]=chosen.name
        with patch.object(bootstrap,"committed_generation",return_value="a"*16):
            bootstrap.main([])
            self.assertTrue((folder/"compose-input.json").exists())
            with patch.object(FAKE_IMPORTER,"sha256",side_effect=AssertionError("unchanged input read")):
                bootstrap.main([])
            FAKE_IMPORTER.main.assert_not_called()

    def test_changed_existing_file_identity_rechecks_hash(self):
        folder=self._active()
        chosen=self.root/"same.osm.pbf";chosen.write_bytes(b"old")
        os.environ["MAP_PBF_FILE"]=chosen.name
        with patch.object(bootstrap,"committed_generation",return_value="a"*16):
            bootstrap.main([])
        chosen.write_bytes(b"replacement")
        with patch.object(bootstrap,"committed_generation",side_effect=["a"*16,"b"*16]),patch.object(bootstrap,"remember_input"):
            bootstrap.main([])
        FAKE_IMPORTER.main.assert_called_once()
        self.assertEqual(os.environ["OSM_SHA256"],hashlib.sha256(b"replacement").hexdigest())

    def test_prepared_region_is_reused_without_import(self):
        self._active()
        chosen=self.root/"previous.osm.pbf";chosen.write_bytes(b"previous")
        os.environ["MAP_PBF_FILE"]=chosen.name
        self.reactivate.return_value="b"*16
        with patch.object(bootstrap,"committed_generation",side_effect=["a"*16,"b"*16]),patch.object(bootstrap,"remember_input") as remember:
            bootstrap.main([])
            FAKE_IMPORTER.main.assert_not_called()
            self.reactivate.assert_called_once_with("a"*16,hashlib.sha256(b"previous").hexdigest())
            remember.assert_called_once()

    def test_bad_selected_checksum_fails_before_import(self):
        self._active()
        chosen=self.root/"new.osm.pbf";chosen.write_bytes(b"new")
        os.environ["MAP_PBF_FILE"]=chosen.name
        os.environ["OSM_SHA256"]="0"*64
        with patch.object(bootstrap,"committed_generation",return_value="a"*16):
            with self.assertRaises(RuntimeError):bootstrap.main([])
        FAKE_IMPORTER.main.assert_not_called()

    def test_failed_validation_never_starts_import_or_provisions_assets(self):
        with patch.object(bootstrap,"committed_generation",side_effect=RuntimeError("mismatch")),patch.object(bootstrap,"prepare_input") as source:
            with self.assertRaises(RuntimeError):bootstrap.main([])
            source.assert_not_called();FAKE_IMPORTER.main.assert_not_called()
            FAKE_STORE.prepare_assets.assert_not_called()

    def test_input_resolution_pinned_and_legacy_local(self):
        self.assertEqual(bootstrap.resolve_input_name(),FAKE_STORE.DEFAULT_NAME)
        os.environ["RMS_LEGACY_OSM_PBF"]="./store/vector/region.osm.pbf"
        self.assertEqual(bootstrap.resolve_input_name(),FAKE_STORE.DEFAULT_NAME)
        (self.root/"region.osm.pbf").write_bytes(b"untouched")
        self.assertEqual(bootstrap.resolve_input_name(),"region.osm.pbf")
        os.environ["RMS_LEGACY_OSM_PBF"]="./store/vector/my region.osm.pbf"
        self.assertEqual(bootstrap.resolve_input_name(),"my region.osm.pbf")

    def test_legacy_empty_default_artifacts_are_preserved(self):
        old=self.root/"region.osm.pbf"
        old.mkdir()
        self.assertEqual(bootstrap.resolve_input_name(),FAKE_STORE.DEFAULT_NAME)
        self.assertTrue(old.is_dir())
        os.environ["RMS_LEGACY_OSM_PBF"]="./store/vector/region.osm.pbf"
        self.assertEqual(bootstrap.resolve_input_name(),FAKE_STORE.DEFAULT_NAME)
        os.environ["MAP_PBF_FILE"]=old.name
        with self.assertRaisesRegex(RuntimeError,"not a file"):
            bootstrap.prepare_input(True)
        self.assertTrue(old.is_dir())
        del os.environ["MAP_PBF_FILE"]
        old.rmdir();old.touch()
        self.assertEqual(bootstrap.resolve_input_name(),FAKE_STORE.DEFAULT_NAME)
        self.assertEqual(old.stat().st_size,0)
        os.environ["MAP_PBF_FILE"]=old.name
        with self.assertRaisesRegex(RuntimeError,"0 bytes"):
            bootstrap.prepare_input(True)
        self.assertTrue(old.is_file())

    def test_nonempty_directory_and_symlink_are_not_default_substitutes(self):
        old=self.root/"region.osm.pbf";old.mkdir();(old/"user-data").touch()
        self.assertEqual(bootstrap.resolve_input_name(),old.name)
        with self.assertRaisesRegex(RuntimeError,"not a file"):
            bootstrap.prepare_input(True)
        other=self.root/"link.osm.pbf";other.symlink_to(old)
        os.environ["MAP_PBF_FILE"]=other.name
        with self.assertRaisesRegex(RuntimeError,"symlink"):
            bootstrap.prepare_input(True)

    def test_compat_routing_distinguishes_implicit_startup_from_maintenance(self):
        self.assertFalse(bootstrap.legacy_direct_import())
        os.environ["RMS_LEGACY_OSM_PBF"]="./store/vector/region.osm.pbf"
        self.assertFalse(bootstrap.legacy_direct_import())
        os.environ["IMPORT_MODE"]="replace"
        self.assertTrue(bootstrap.legacy_direct_import())
        os.environ["IMPORT_MODE"]="auto"
        os.environ["RMS_LEGACY_OSM_PBF"]="C:/GIS/explicit.osm.pbf"
        self.assertTrue(bootstrap.legacy_direct_import())
        os.environ["MAP_PBF_FILE"]="chosen.osm.pbf"
        self.assertFalse(bootstrap.legacy_direct_import())

    def test_custom_source_conflicts_and_invalid_names_fail_closed(self):
        os.environ["RMS_LEGACY_OSM_PBF"]="C:/GIS/old.osm.pbf"
        with self.assertRaises(RuntimeError):bootstrap.resolve_input_name()
        os.environ["MAP_PBF_FILE"]="new.osm.pbf"
        with self.assertRaises(RuntimeError):bootstrap.resolve_input_name()
        os.environ["RMS_LEGACY_OSM_PBF"]="./store/vector/"+FAKE_STORE.DEFAULT_NAME
        os.environ["RMS_PBF_CUSTOM_DIR"]="C:/GIS"
        self.assertEqual(bootstrap.resolve_input_name(),"new.osm.pbf")
        for bad in ("../bad.osm.pbf","a/b.osm.pbf","a\\b.osm.pbf","wrong.zip"):
            os.environ["MAP_PBF_FILE"]=bad
            with self.assertRaises(RuntimeError):bootstrap.resolve_input_name()

    def test_missing_custom_file_never_downloads_default(self):
        os.environ["MAP_PBF_FILE"]="my.osm.pbf"
        with patch.object(FAKE_STORE,"download_default_to",create=True) as dl:
            with self.assertRaises(RuntimeError):bootstrap.prepare_input(True)
            dl.assert_not_called()

    def test_shared_store_selection_validates_file_and_all_ancestors(self):
        def encoded(path):return base64.urlsafe_b64encode(path.encode()).decode().rstrip("=")
        shared=self.root/"shared";nested=shared/"data"/"новые карты";nested.mkdir(parents=True)
        path=nested/"карта ' & sample.pbf";path.write_bytes(b"fixture")
        (shared/"vector").mkdir();(shared/"vector"/"alias").symlink_to(nested,target_is_directory=True)
        (shared/"vector"/"alias.osm.pbf").symlink_to(path)
        with patch.object(bootstrap,"SHARED_STORE",shared):
            good=encoded("store:data/новые карты/карта ' & sample.pbf")
            os.environ["MAP_PBF_STORE_ID"]=good
            os.environ["MAP_PBF_FILE"]="irrelevant.osm.pbf"
            self.assertEqual(bootstrap.prepare_input(True),path)
            self.assertEqual(bootstrap.shared_pbf_path(good),path)
            for token in ("store:data/../secret.pbf","store:data//a.pbf","store:projects/a.pbf","store:data/.hidden.pbf","store:data/abs\\a.pbf","store:vector/alias/a.pbf","store:vector/alias.osm.pbf","store:data/missing.pbf","store:data/новые карты/карта % sample.pbf","store:data/other.tif"):
                with self.subTest(token=token),self.assertRaises(RuntimeError):bootstrap.shared_pbf_path(encoded(token))
            for invalid in ("!!","abc=","a", "x"*1385):
                with self.assertRaises(RuntimeError):bootstrap.shared_pbf_path(invalid)
            with patch.object(bootstrap,"committed_generation",side_effect=AssertionError("database accessed")),patch.object(FAKE_STORE,"download_default_to",create=True) as dl:
                # Explicit missing Store file must fail, not fall back to default.
                os.environ["MAP_PBF_STORE_ID"]=encoded("store:data/missing.pbf")
                with self.assertRaises(RuntimeError):bootstrap.main(["check-store"])
                dl.assert_not_called()
            self.assertEqual(path.read_bytes(),b"fixture")

    def test_shared_store_header_check_is_read_only_and_rejects_bad_header(self):
        from types import SimpleNamespace
        shared=self.root/"shared";shared.mkdir();(shared/"vector").mkdir();path=shared/"vector"/"fresh.osm.pbf";path.write_bytes(b"fixture")
        os.environ["MAP_PBF_STORE_ID"]=base64.urlsafe_b64encode(b"store:vector/fresh.osm.pbf").decode().rstrip("=")
        fake_header=SimpleNamespace(returncode=0,stdout=b'{"file":{"format":"PBF"},"header":{"with_history":false}}')
        with patch.object(bootstrap,"SHARED_STORE",shared),patch.object(bootstrap,"committed_generation",side_effect=AssertionError("database accessed")),patch.object(bootstrap.subprocess,"run",return_value=fake_header) as run,patch.object(FAKE_IMPORTER,"bounded_int",lambda v,*_:int(v),create=True),patch.object(FAKE_IMPORTER,"MAX_PBF_GIB",512,create=True),patch.object(FAKE_IMPORTER,"GIB",2**30,create=True),patch.object(FAKE_IMPORTER,"regular",lambda p,_:p.stat().st_size,create=True):
            bootstrap.main(["check-store"]);run.assert_called_once_with(["osmium","fileinfo","-j",str(path)],capture_output=True,timeout=30)
            fake_header.stdout=b'{"file":{"format":"PBF"},"header":{"with_history":true}}'
            with self.assertRaises(RuntimeError):bootstrap.main(["check-store"])
            with self.assertRaises(RuntimeError):bootstrap.main(["manual"])
            FAKE_IMPORTER.main.assert_not_called()

    def test_shared_store_selection_uses_independent_generation_and_reuses_history(self):
        old="a"*16;new="b"*16;self._active();shared=self.root/"shared";shared.mkdir();(shared/"data").mkdir();path=shared/"data"/"selected.pbf";path.write_bytes(b"new fixture")
        os.environ["MAP_PBF_STORE_ID"]=base64.urlsafe_b64encode(b"store:data/selected.pbf").decode().rstrip("=")
        with patch.object(bootstrap,"SHARED_STORE",shared),patch.object(bootstrap,"committed_generation",side_effect=[old,new]),patch.object(bootstrap,"remember_input"):
            bootstrap.main([])
            self.assertEqual(FAKE_IMPORTER.SOURCE,path);FAKE_IMPORTER.main.assert_called_once()
            self.assertEqual(os.environ["IMPORT_MODE"],"auto");self.assertEqual(os.environ["RMS_BOOTSTRAP_EXPECTED_GENERATION"],old)
            self.reactivate.assert_called_once_with(old,hashlib.sha256(path.read_bytes()).hexdigest())

    def test_empty_db_validation_never_overwrites_orphan_generation(self):
        # Context-capable mock cursor; no actual database.
        from unittest.mock import MagicMock
        conn=MagicMock()
        conn.cursor.return_value.__enter__.return_value.fetchone.return_value=[True]
        fake_db=Mock();fake_db.connect.return_value=conn
        with patch.object(FAKE_IMPORTER,"ROOT",self.root,create=True),patch.object(FAKE_IMPORTER,"psycopg2",fake_db,create=True),patch.object(FAKE_IMPORTER,"read_state",return_value=None,create=True):
            self.assertIsNone(bootstrap.committed_generation())
            conn.rollback.assert_called_once();conn.close.assert_called_once()
            (self.root/"0123456789abcdef").mkdir()
            with self.assertRaises(RuntimeError):bootstrap.committed_generation()
            self.assertEqual(conn.close.call_count,2)

if __name__=="__main__":unittest.main()
