"""Offline release policy and context tests. No Docker registry or network calls."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from tools import release_docker as rel

REV="a"*40
DIG="sha256:"+"b"*64

class ReleaseTests(unittest.TestCase):
    def test_only_versioned_family_tags(self):
        for v in ("v1.2.3","v0.0.0","v1.2.3-rc.1"):
            self.assertEqual(rel.release_version(v),v)
            self.assertEqual(rel.release_image("cuda",v),f"ghcr.io/uia-zyx/rust-map-studio:cuda-{v}")
        for v in ("latest","1.2.3","v01.2.3","v1.2.3+build","v1.2.3;echo","v1.2.3\n","v1.2.3-"):
            with self.assertRaises(rel.ReleaseError):rel.release_version(v)
        with self.assertRaises(rel.ReleaseError):rel.release_image("other","v1.2.3")

    def test_exact_latest_validation_only(self):
        def run(number,sha=REV,event="push",status="completed",conclusion="success",attempt=1):
            return dict(run_number=number,run_attempt=attempt,id=number,head_sha=sha,event=event,status=status,conclusion=conclusion)
        self.assertEqual(rel.validation_status([run(1),run(2,sha="c"*40),run(3,event="pull_request")],REV),"success")
        self.assertEqual(rel.validation_status([run(1),run(2,status="in_progress")],REV),"pending")
        self.assertEqual(rel.validation_status([run(1),run(1,attempt=2,conclusion="failure")],REV),"failed")
        self.assertEqual(rel.validation_status([run(4,event="workflow_dispatch")],REV),"success")
        self.assertEqual(rel.validation_status([run(4,event="pull_request")],REV),"missing")

    def test_context_allowlist_rejects_data_and_secrets(self):
        for path in ("src/main.rs","src/server/project_services/builtin.rs","web/src/app/App.tsx","sdk/README.md","sdk/examples/render_vector.rs","LICENSE","examples/presets/symbols/a.svg","data/roads.geojson","Dockerfile"):
            self.assertTrue(rel.allowed_path(path,False),path)
        for path in ("data/private.geojson","src/import.pbf","web/.env.local","web/store/a.json","web/private/file.json",
                     "examples/presets/data.gpkg","examples/presets/key.pem","projects/a.json","src/server/projects/a.json","sdk/python/private/a.json","sdk/.env.local",
                     "src/../other.rs","/src/main.rs","web/node_modules/file.js"):
            self.assertFalse(rel.allowed_path(path,False),path)
        self.assertTrue(rel.allowed_path("examples/import/import.py",True))
        self.assertTrue(rel.allowed_path("tools/tegola-ipc/go.mod",False))
        self.assertTrue(rel.allowed_path("tools/tegola-ipc/main.go",False))
        self.assertFalse(rel.allowed_path("tools/tegola-ipc/.env.local",False))
        self.assertFalse(rel.allowed_path("examples/config/renderer.env",True))
        self.assertFalse(rel.allowed_path("examples/.env",True))
        self.assertFalse(rel.allowed_path("examples/store/vector/region.osm.pbf",True))

    def test_reviewed_vendor_notice_included_without_broad_extension_allowlist(self):
        for path in rel.REVIEWED_VENDOR_NOTICES:
            self.assertTrue(rel.allowed_path(path,False),path)
            self.assertFalse(rel.allowed_path(path,True),path)
        self.assertFalse(rel.allowed_path("web/private/LICENSE",False))
        self.assertFalse(rel.allowed_path("web/unreviewed.txt",False))
        self.assertTrue(rel.allowed_path(rel.REVIEWED_EXACT_SHADER,False))
        self.assertFalse(rel.allowed_path("src/private/unreviewed.wgsl",False))
        self.assertEqual(len(rel.REVIEWED_PBR_MAPS),20)
        for path in rel.REVIEWED_PBR_MAPS:self.assertTrue(rel.allowed_path(path,False),path)
        self.assertFalse(rel.allowed_path("src/engine/material_assets/unknown.jpg",False))
        self.assertTrue(rel.allowed_path("src/engine/scene_assets/leaf_cutout.png",False))
        self.assertFalse(rel.allowed_path("src/engine/scene_assets/unknown.png",False))
        root=Path(__file__).resolve().parents[1]
        self.assertEqual((root/"web/src/vendor/liquid-glass/LICENSE").read_bytes(),
                         (root/"web/public/third-party/liquid-glass-LICENSE.txt").read_bytes())

    def test_existing_or_opaque_registry_state_never_overwrites(self):
        with patch.object(rel,"inspect_digest",return_value=DIG):
            with self.assertRaisesRegex(rel.ReleaseError,"already exists"):rel.preflight("v1.2.3")
        with patch.object(rel,"run",return_value=subprocess.CompletedProcess([],1,"","unauthorized: not found")):
            with self.assertRaises(rel.ReleaseError):rel.inspect_digest("example",missing_ok=True)
        with patch.object(rel,"run",return_value=subprocess.CompletedProcess([],1,"","manifest unknown")):
            self.assertIsNone(rel.inspect_digest("example",missing_ok=True))

    def test_publish_waits_for_all_image_smoke_before_final_tags(self):
        with tempfile.TemporaryDirectory() as temp:
            path=Path(temp)/"summary"
            events=[]
            def build(context,kind,*args):events.append(("build",kind));return DIG
            def smoke(kind,*args):events.append(("smoke",kind))
            def command(args,**kw):events.append(("promote",args[5]));return subprocess.CompletedProcess(args,0)
            with (patch.dict(os.environ,{"GITHUB_STEP_SUMMARY":str(path)}),
                  patch.object(rel,"validate_ref",return_value=("v1.2.3",REV)),
                  patch.object(rel,"preflight",side_effect=lambda *a:events.append(("preflight",None))),
                  patch.object(rel,"prepare_context",return_value=Path(temp)),
                  patch.object(rel,"build_digest",side_effect=build),
                  patch.object(rel,"smoke_image",side_effect=smoke),
                  patch.object(rel,"run",side_effect=command),
                  patch.object(rel,"inspect_digest",return_value=DIG)):
                rel.publish()
            first=next(i for i,e in enumerate(events) if e[0]=="promote")
            self.assertEqual([e for e in events[:first] if e[0]=="smoke"],
                             [("smoke","standard"),("smoke","cuda"),("smoke","importer")])
            self.assertEqual(sum(e[0]=="preflight" for e in events),2)
            self.assertEqual(sum(e[0]=="promote" for e in events),4)
            self.assertIn(rel.release_image("cuda","v1.2.3"),path.read_text())

    def test_failed_image_smoke_never_promotes(self):
        with (patch.object(rel,"validate_ref",return_value=("v1.2.3",REV)),
              patch.object(rel,"preflight"),patch.object(rel,"prepare_context",return_value=Path(".")),
              patch.object(rel,"build_digest",return_value=DIG),
              patch.object(rel,"smoke_image",side_effect=rel.ReleaseError("fixture smoke failure")),
              patch.object(rel,"run") as docker):
            with self.assertRaises(rel.ReleaseError):rel.publish()
            docker.assert_not_called()

if __name__=="__main__":unittest.main()
