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
    def _env(self, path, event="workflow_dispatch", ref="refs/tags/v0.2.0"):
        return dict(GITHUB_ACTIONS="true", GITHUB_EVENT_NAME=event, GITHUB_REF=ref,
                    GITHUB_REPOSITORY=rel.REPOSITORY, GITHUB_SHA=REV, GITHUB_EVENT_PATH=str(path))

    def test_dispatch_requires_exact_published_canonical_remote_tag(self):
        release={"tag_name":"v0.2.0","draft":False,"published_at":"2026-12-31T00:00:00Z"}
        tag={"ref":"refs/tags/v0.2.0","object":{"type":"commit","sha":REV}}
        done=subprocess.CompletedProcess([],0,"","")
        with tempfile.TemporaryDirectory() as temp:
            path=Path(temp)/"event.json";path.write_text("{}")
            with (patch.dict(os.environ,self._env(path),clear=True),
                  patch.object(rel,"git",return_value=REV),patch.object(rel,"run",return_value=done),
                  patch.object(rel,"github_api",side_effect=[release,tag]) as api):
                self.assertEqual(rel.validate_ref(),("v0.2.0",REV))
                self.assertEqual(api.call_args_list[0].args,("GET","/releases/tags/v0.2.0"))
            for env in (self._env(path,ref="refs/heads/main"),
                        dict(self._env(path),GITHUB_REPOSITORY="other/repo"),
                        self._env(path,ref="refs/tags/latest")):
                with (patch.dict(os.environ,env,clear=True),
                      patch.object(rel,"github_api") as api):
                    with self.assertRaises(rel.ReleaseError):rel.validate_ref()
                    api.assert_not_called()
            for bad in (dict(release,draft=True),dict(release,published_at=None),
                        dict(release,tag_name="v0.1.0"),None):
                with (patch.dict(os.environ,self._env(path),clear=True),
                      patch.object(rel,"git",return_value=REV),patch.object(rel,"run",return_value=done),
                      patch.object(rel,"github_api",return_value=bad)):
                    with self.assertRaisesRegex(rel.ReleaseError,"published"):rel.validate_ref()
            with (patch.dict(os.environ,self._env(path),clear=True),
                  patch.object(rel,"git",return_value=REV),patch.object(rel,"run",return_value=done),
                  patch.object(rel,"github_api",side_effect=[release,dict(tag,object={"type":"commit","sha":"b"*40})])):
                with self.assertRaisesRegex(rel.ReleaseError,"no longer matches"):rel.validate_ref()
            with (patch.dict(os.environ,self._env(path),clear=True),
                  patch.object(rel,"git",side_effect=[REV,"b"*40]),patch.object(rel,"run",return_value=done),
                  patch.object(rel,"github_api") as api):
                with self.assertRaisesRegex(rel.ReleaseError,"exact event commit"):rel.validate_ref()
                api.assert_not_called()
            with (patch.dict(os.environ,self._env(path),clear=True),
                  patch.object(rel,"git",return_value=REV),
                  patch.object(rel,"run",return_value=subprocess.CompletedProcess([],1,"","")),
                  patch.object(rel,"github_api") as api):
                with self.assertRaisesRegex(rel.ReleaseError,"not in canonical main"):rel.validate_ref()
                api.assert_not_called()

    def test_existing_release_event_path_unchanged(self):
        with tempfile.TemporaryDirectory() as temp:
            path=Path(temp)/"event.json"
            path.write_text(json.dumps({"action":"published","release":{"tag_name":"v0.1.0","draft":False}}))
            with (patch.dict(os.environ,self._env(path,event="release",ref="refs/tags/v0.1.0"),clear=True),
                  patch.object(rel,"git",return_value=REV),
                  patch.object(rel,"run",return_value=subprocess.CompletedProcess([],0,"","")),
                  patch.object(rel,"github_api") as api):
                self.assertEqual(rel.validate_ref(),("v0.1.0",REV))
                api.assert_not_called()

    def test_dispatch_annotated_tag_peeled_exact_commit(self):
        annotated="b"*40
        with patch.object(rel,"github_api",side_effect=[
            {"ref":"refs/tags/v0.2.0","object":{"type":"tag","sha":annotated}},
            {"sha":annotated,"object":{"type":"commit","sha":REV}}]):
            self.assertEqual(rel.remote_tag_commit("v0.2.0"),REV)

    def test_one_time_bootstrap_never_retags_or_overwrites(self):
        with patch.object(rel,"github_api") as api:
            with self.assertRaises(rel.ReleaseError):rel._bootstrap_version("v0.2.2")
            api.assert_not_called()
        base={"deleted":False,"forced":False,"ref":"refs/heads/main","after":REV}
        main={"ref":"refs/heads/main","object":{"type":"commit","sha":REV}}
        tag={"ref":"refs/tags/v0.2.1","object":{"type":"commit","sha":REV}}
        release={"tag_name":"v0.2.1","draft":False,"published_at":"2026-12-31T00:00:00Z"}
        with tempfile.TemporaryDirectory() as temp:
            path=Path(temp)/"event.json";path.write_text(json.dumps(base))
            env=self._env(path,event="push",ref="refs/heads/main")
            def body(existing_tag=None,existing_release=None,listed=None,main_ref=main):
                calls=[];created=False;published=False
                def api(method,suffix,payload=None,**kwargs):
                    nonlocal created,published
                    calls.append((method,suffix,payload))
                    if method=="POST":
                        if suffix=="/git/refs":created=True
                        elif suffix=="/releases":published=True
                        return {}
                    if suffix=="/git/ref/tags/v0.2.1":return tag if created else existing_tag
                    if suffix=="/releases/tags/v0.2.1":return release if published else existing_release
                    if suffix.startswith("/releases?"):return listed or []
                    if suffix=="/git/ref/heads/main":return main_ref
                    if suffix.startswith("/actions/workflows/"):
                        return {"state":"active","path":".github/workflows/"+suffix.split("/")[-1]}
                    raise AssertionError(suffix)
                return calls,api
            for kwargs in ({"existing_tag":tag},{"existing_release":release},
                           {"listed":[dict(release,draft=True)]},
                           {"main_ref":dict(main,object={"type":"commit","sha":"b"*40})}):
                calls,api=body(**kwargs)
                with (patch.dict(os.environ,env,clear=True),patch.object(rel,"git",return_value=REV),
                      patch.object(rel,"github_api",side_effect=api)):
                    with self.assertRaises(rel.ReleaseError):rel.bootstrap_v021()
                    self.assertFalse(any(c[0]=="POST" for c in calls))
            calls,api=body()
            with (patch.dict(os.environ,env,clear=True),patch.object(rel,"git",return_value=REV),
                  patch.object(rel,"github_api",side_effect=api)):
                rel.bootstrap_v021()
            writes=[c for c in calls if c[0]=="POST"]
            self.assertEqual([c[1] for c in writes],["/git/refs","/releases",
                "/actions/workflows/release-images.yml/dispatches","/actions/workflows/release-sdk.yml/dispatches"])
            self.assertEqual(writes[0][2],{"ref":"refs/tags/v0.2.1","sha":REV})
            self.assertEqual(writes[1][2]["target_commitish"],REV)
            self.assertFalse(writes[1][2]["draft"])
            self.assertEqual(writes[2][2],{"ref":"v0.2.1"})
            self.assertEqual(writes[3][2],{"ref":"v0.2.1"})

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
        self.assertTrue(rel.allowed_path("examples/import/contour_store.py",True))
        self.assertTrue(rel.allowed_path("tools/tegola-ipc/go.mod",False))
        self.assertTrue(rel.allowed_path("tools/tegola-ipc/main.go",False))
        self.assertFalse(rel.allowed_path("tools/tegola-ipc/.env.local",False))
        self.assertFalse(rel.allowed_path("tools/tegola-ipc/unreviewed.go",False))
        self.assertFalse(rel.allowed_path("examples/config/renderer.env",True))
        self.assertFalse(rel.allowed_path("examples/.env",True))
        self.assertFalse(rel.allowed_path("examples/store/vector/region.osm.pbf",True))
        self.assertTrue(rel.allowed_path("examples/scene3d/blender/render_glb.py",False))
        self.assertTrue(rel.allowed_path("examples/scene3d/blender/water_material.py",False))
        self.assertFalse(rel.allowed_path("examples/scene3d/blender/water_material.py",True))
        self.assertFalse(rel.allowed_path("examples/scene3d/blender/render_glb.py",True))
        for module in ("forest_proxies.py","weather_volume.py"):
            self.assertTrue(rel.allowed_path("examples/scene3d/blender/"+module,False))
            self.assertFalse(rel.allowed_path("examples/scene3d/blender/"+module,True))
        self.assertFalse(rel.allowed_path("examples/scene3d/blender/local_job.py",False))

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

    def test_release_archive_contains_every_local_copy_source(self):
        rev=subprocess.check_output(["git","rev-parse","HEAD"],text=True).strip()
        with tempfile.TemporaryDirectory() as temp:
            root=Path(temp)
            renderer=rel.prepare_context(rev,root/"renderer",False)
            self.assertTrue((renderer/"docker/install-duckdb-spatial.sh").is_file())
            rel.prepare_context(rev,root/"importer",True)
            # A glob matching main.go alone used to pass the preflight
            # while the actual Go compiler failed due to missing files.
            tracked=subprocess.check_output(["git","ls-tree","-r","--name-only",rev],text=True).splitlines()
            expected=sorted(n for n in tracked if n.startswith("tools/tegola-ipc/") and n.endswith(".go"))
            self.assertEqual(expected, sorted(str(p.relative_to(renderer)) for p in (renderer/"tools/tegola-ipc").glob("*.go")))
            (renderer/"tools/tegola-ipc/page_runtime.go").unlink()
            with self.assertRaisesRegex(rel.ReleaseError,"page_runtime.go"):
                rel.verify_copy_sources(renderer,renderer/"Dockerfile",tracked)
            (renderer/"docker/install-duckdb-spatial.sh").unlink()
            with self.assertRaisesRegex(rel.ReleaseError,"docker/install-duckdb-spatial.sh"):
                rel.verify_copy_sources(renderer,renderer/"Dockerfile")
        self.assertTrue(rel.allowed_path("docker/install-duckdb-spatial.sh",False))
        self.assertFalse(rel.allowed_path("docker/unreviewed.sh",False))
        self.assertFalse(rel.allowed_path("docker/.env",False))

    def test_recover_only_unchanged_v021_and_original_verified_jobs(self):
        fixed=rel.RECOVERY_REVISION
        run_info=dict(id=rel.RECOVERY_RUN,head_sha=fixed,path=".github/workflows/release-images.yml",
                      event="workflow_dispatch",status="completed",conclusion="failure")
        expected={"gate":"success","direct / real-direct":"success","catalog / data-catalog":"success",
                  "regional / full-region":"success","profile / auto-profile":"success","cuda":"skipped",
                  "core":"skipped","sdk":"skipped","publish":"failure"}
        jobs=[dict(name=k,status="completed",conclusion=v) for k,v in expected.items()]
        main=dict(ref="refs/heads/main",object=dict(type="commit",sha=REV))
        with tempfile.TemporaryDirectory() as temp:
            path=Path(temp)/"event.json"
            path.write_text(json.dumps(dict(deleted=False,forced=False,ref="refs/heads/main",after=REV)))
            env=dict(self._env(path,event="push",ref="refs/heads/main"),GH_TOKEN="fixture")
            def verify(tag=fixed, original=run_info, results=jobs, validation="success", main_ref=main):
                def api(method,suffix,**kwargs):
                    self.assertEqual(method,"GET")
                    return {"/git/ref/heads/main":main_ref,
                            f"/actions/runs/{rel.RECOVERY_RUN}":original,
                            f"/actions/runs/{rel.RECOVERY_RUN}/jobs?per_page=100":dict(jobs=results,total_count=len(results))}[suffix]
                return (patch.dict(os.environ,env,clear=True),
                        patch.object(rel,"git",side_effect=[REV,fixed]),
                        patch.object(rel,"run",return_value=subprocess.CompletedProcess([],0,"","")),
                        patch.object(rel,"github_api",side_effect=api),
                        patch.object(rel,"published_release"),
                        patch.object(rel,"remote_tag_commit",return_value=tag),
                        patch.object(rel,"query_validation",return_value=validation))
            from contextlib import ExitStack
            with ExitStack() as stack:
                for m in verify():stack.enter_context(m)
                self.assertEqual(rel.verify_recovery_v021(),("v0.2.1",fixed))
            for bad in (dict(tag=REV),dict(original=dict(run_info,head_sha=REV)),
                        dict(results=jobs[:-1]),dict(results=[dict(j,conclusion="failure") if j["name"]=="gate" else j for j in jobs]),
                        dict(validation="failed"),dict(main_ref=dict(main,object=dict(type="commit",sha=fixed)))):
                with ExitStack() as stack:
                    for m in verify(**bad):stack.enter_context(m)
                    with self.assertRaises(rel.ReleaseError):rel.verify_recovery_v021()
            with patch.dict(os.environ,dict(env,GITHUB_REF="refs/heads/another"),clear=True):
                with self.assertRaises(rel.ReleaseError):rel.verify_recovery_v021()
        with patch.object(rel,"verify_recovery_v021",return_value=("v0.2.1",fixed)), patch.object(rel,"_publish_verified") as pub:
            rel.recover_v021()
            pub.assert_called_once_with("v0.2.1",fixed)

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
