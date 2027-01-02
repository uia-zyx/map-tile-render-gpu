"""Mock daemon/probe transitions; no Docker daemon or hardware assumptions."""
import json
import subprocess
from tempfile import TemporaryDirectory
import os
import unittest
from unittest.mock import patch
from pathlib import Path

from tools import start_renderer as start
from tools import release_docker as release


def result(code=0, stdout="", stderr=""):
    return subprocess.CompletedProcess([],code,stdout,stderr)


def evidence(vendor="0x10de", backend="Vulkan", hardware=True, software=False):
    return result(stdout="driver log\n"+json.dumps({
        "adapter":"actual NVIDIA", "vendor":vendor, "backend":backend,
        "hardware_confirmed":hardware, "software":software})+"\n")


class FakeDocker:
    def __init__(self, active=(), outcomes=(), up_code=0, stop_code=0):
        self.active=set(active)
        self.outcomes=list(outcomes)
        self.calls=[]
        self.up_code=up_code
        self.stop_code=stop_code
    def actual_probe(self, candidate):
        self.calls.append(("probe",candidate.service,candidate.env))
        return self.outcomes.pop(0)
    def compose(self, args, env=None, capture=True, timeout=None):
        self.calls.append((tuple(args),env))
        if "ps" in args:
            return result(stdout="\n".join(sorted(self.active)))
        if "stop" in args:
            self.active.difference_update(args[args.index("stop")+1:])
            return result(self.stop_code)
        if "up" in args:
            self.active.add(args[-1])
            return result(self.up_code)
        if "start" in args:
            self.active.update(args[args.index("start")+1:])
            return result()
        return result()


class LauncherTests(unittest.TestCase):
    def test_importer_docker_copy_sources_are_in_reviewed_context(self):
        # The examples context is deny-by-default; every literal COPY input
        # must be an existing path and individually allowed. This prevents a
        # new test/source path from working on host but breaking BuildKit.
        examples = Path(__file__).resolve().parents[1] / "examples"
        ignore = (examples / ".dockerignore").read_text().splitlines()
        allowed = {line[1:] for line in ignore if line.startswith("!")}
        for dockerfile in (examples / "import/Dockerfile", examples / "import/storage/Dockerfile"):
            for line in dockerfile.read_text().splitlines():
                if not line.startswith("COPY "):
                    continue
                for source in line.split()[1:-1]:
                    with self.subTest(dockerfile=str(dockerfile), source=source):
                        self.assertTrue((examples / source).is_file(), source)
                        self.assertIn(source, allowed, source)
                        # BuildKit cannot traverse a denied parent directory
                        # to reach an explicitly included file.
                        for parent in Path(source).parents:
                            if parent != Path("."):
                                self.assertIn(parent.as_posix() + "/", allowed, parent)
                        # The published managed-import image uses a separate
                        # reviewed release context. Check the same literal
                        # COPY inputs against that exact file manifest too.
                        if dockerfile == examples / "import/Dockerfile":
                            self.assertIn("examples/" + source, release.IMPORT_PATHS, source)

    def test_https_resolved_origin_and_no_plain_renderer_ports(self):
        services={name:{"environment":{"MAP_TILEJSON_ORIGIN":"https://localhost:8443"}} for name in start.RENDERERS}
        services["https"]={"environment":{"MAP_HTTPS_HOST":"localhost"},"ports":[{"target":443,"published":"8443"}]}
        config={"services":services}
        self.assertEqual(start.https_url(config),"https://localhost:8443/")
        services["renderer-cuda"]["ports"]=[{"target":8080,"published":"8080"}]
        with self.assertRaises(start.LaunchError):
            start.https_url(config)
        services["renderer-cuda"].pop("ports")
        services["renderer"]["environment"]["MAP_TILEJSON_ORIGIN"]="https://*:8443"
        services["https"]["environment"]["MAP_HTTPS_HOST"]="*"
        with self.assertRaises(start.LaunchError):
            start.https_url(config)

    def test_https_launch_selects_actual_backend_and_copies_no_trust(self):
        services={name:{"environment":{"MAP_TILEJSON_ORIGIN":"https://localhost:8443"}} for name in start.RENDERERS}
        services["https"]={"environment":{"MAP_HTTPS_HOST":"localhost"},"ports":[{"target":443,"published":"8443"}]}
        fake=FakeDocker()
        fake.cli=lambda *a,**k:result(stdout="ssh://operator@remote")
        start.launch_https(fake,{"services":services},start.CPU,False)
        self.assertEqual(fake.calls[0][0][-1],"https")
        self.assertEqual(fake.calls[0][1]["MAP_HTTPS_UPSTREAM"],"renderer-cpu")
        self.assertEqual(len(fake.calls),1)

    def test_cuda_strict_probe_and_selection(self):
        c=start.candidates("cuda",False,True,False)[0]
        self.assertEqual((c.service,c.backend),("renderer-cuda","Cuda"))
        self.assertFalse(start.inspect_probe(evidence(backend="Cuda"),c)[0])
        r=result(stdout=json.dumps({"adapter":"RTX 4060","vendor":"0x10de","backend":"Cuda","hardware_confirmed":True,"software":False,"kernel_readback_verified":True}))
        self.assertTrue(start.inspect_probe(r,c)[0])
        self.assertFalse(start.inspect_probe(r,start.Candidate("renderer-nvidia","NVIDIA","nvidia"))[0])
        cfg={"services":{"renderer":{"environment":{"MAP_RENDERER":"cuda","MAP_GPU_VENDOR":"nvidia"}}}}
        self.assertEqual(start.selection_from_config(cfg,"auto",False),("cuda",True,"auto"))
        self.assertEqual(start.selection_from_config(cfg,"cuda",False),("cuda",True,"auto"))

    def test_strict_actual_evidence_only(self):
        gpu=start.Candidate("renderer-nvidia","NVIDIA","nvidia")
        self.assertTrue(start.inspect_probe(evidence(),gpu)[0])
        for bad in [evidence("0x8086"),evidence("0x0000"),evidence(hardware=False),
                    evidence(software=True),evidence(hardware="true"),
                    evidence(backend="Dx12"),result(stdout="no json"),
                    result(1,evidence().stdout)]:
            self.assertFalse(start.inspect_probe(bad,gpu)[0])
        self.assertFalse(start.inspect_probe(evidence(),start.Candidate(
            "renderer-wslg","WSLg","nvidia",backend="Gl"))[0])
        self.assertTrue(start.inspect_probe(evidence(backend="Gl"),start.Candidate(
            "renderer-wslg","WSLg","nvidia",backend="Gl"))[0])

    def test_legacy_config_strict_respected(self):
        cfg={"services":{"renderer":{"environment":["MAP_REQUIRE_HARDWARE_GPU=1","MAP_AI_API_KEY=secret"]}}}
        self.assertTrue(start.strict_from_config(cfg,"auto",False))
        self.assertFalse(start.strict_from_config(cfg,"cpu",False))
        self.assertTrue(start.strict_from_config(cfg,"nvidia",False))
        with self.assertRaises(start.LaunchError):
            start.strict_from_config(cfg,"cpu",True)
        cfg["services"]["renderer"]["environment"]={"MAP_REQUIRE_HARDWARE_GPU":"oops"}
        with self.assertRaises(start.LaunchError):
            start.strict_from_config(cfg,"auto",False)

    def test_auto_selection_does_not_override_strict_vendor_backend(self):
        cfg={"services":{"renderer":{"environment":{
            "MAP_RENDERER":"gpu", "MAP_REQUIRE_HARDWARE_GPU":"0",
            "MAP_GPU_VENDOR":"nvidia", "MAP_GPU_BACKEND":"vulkan"}}}}
        mode, strict, backend=start.selection_from_config(cfg,"auto",False)
        self.assertEqual((mode,strict,backend),("nvidia",True,"vulkan"))
        q=start.candidates(mode,True,True,True,
                           drm_nodes=[("/dev/dri/renderD128",44,"amd")],
                           wslg_ready=True,backend=backend)
        self.assertEqual([x.service for x in q],["renderer-nvidia"])
        self.assertEqual(q[0].env["MAP_GPU_BACKEND"],"vulkan")
        self.assertFalse(start.inspect_probe(evidence(backend="Gl"),q[0])[0])
        fake=FakeDocker(active=["renderer","db"],outcomes=[(False,"no NVIDIA")])
        with self.assertRaises(start.LaunchError):
            start.choose(fake,q,mode,strict)
        self.assertEqual(fake.active,{"renderer","db"})

    def test_config_selection_and_explicit_mode_precedence(self):
        env={"MAP_RENDERER":"auto", "MAP_GPU_VENDOR":"amd", "MAP_GPU_BACKEND":"gl"}
        cfg={"services":{"renderer":{"environment":env}}}
        self.assertEqual(start.selection_from_config(cfg,"auto",False),("amd",False,"gl"))
        self.assertEqual(start.selection_from_config(cfg,"intel",False),("intel",True,"gl"))
        env["MAP_GPU_BACKEND"]="vulkan"
        self.assertEqual(start.selection_from_config(cfg,"wslg-gl",False),("wslg-gl",True,"gl"))
        env["MAP_RENDERER"]="cpu"
        self.assertEqual(start.selection_from_config(cfg,"auto",False),("cpu",False,"auto"))
        with self.assertRaises(start.LaunchError):
            start.selection_from_config(cfg,"auto",True)
        env["MAP_REQUIRE_HARDWARE_GPU"]="1"
        with self.assertRaises(start.LaunchError):
            start.selection_from_config(cfg,"auto",False)
        self.assertEqual(start.selection_from_config(cfg,"cpu",False),("cpu",False,"auto"))
        env["MAP_RENDERER"]="auto"
        env["MAP_GPU_VENDOR"]="unknown"
        with self.assertRaises(start.LaunchError):
            start.selection_from_config(cfg,"auto",False)

    def test_daemon_facts_does_not_infer_local_drm_for_remote_context(self):
        class Daemon:
            def cli(self,args,**kw):
                if args[0]=="info":
                    return result(stdout=json.dumps({"OSType":"linux","KernelVersion":"microsoft-standard-WSL2"}))
                return result(stdout="ssh://gpu-remote")
        with (patch.object(start.platform,"system",return_value="Linux"),
              patch.object(start.platform,"release",return_value="microsoft"),
              patch.dict(start.os.environ,{},clear=True)):
            self.assertEqual(start.daemon_facts(Daemon()),(True,False))

    def test_local_env_overrides_and_host_uid(self):
        with TemporaryDirectory() as td:
            base=Path(td)
            file=base/"compose.yml"
            file.touch()
            (base/".env").write_text("MAP_UID=1234\n")
            (base/".env.local").write_text("MAP_GID=2345\n")
            docker=start.Docker(file)
            self.assertEqual(docker.prefix[-4:], ["--env-file",str(base/".env"),"--env-file",str(base/".env.local")])
            self.assertEqual(docker.host_ids,{})
            (base/".env.local").unlink()
            docker=start.Docker(file)
            self.assertNotIn("--env-file",docker.prefix)
            if hasattr(os,"getuid") and os.getuid()!=0:
                self.assertEqual(docker.host_ids,{"MAP_GID":str(os.getgid())})

    def test_local_env_without_public_defaults_is_optional(self):
        with TemporaryDirectory() as td:
            base=Path(td);file=base/"compose.yml";file.touch()
            self.assertNotIn("--env-file",start.Docker(file).prefix)
            self.assertFalse((base/".env.local").exists())
            (base/".env.local").write_text("MAP_PORT=18080\n")
            self.assertEqual(start.Docker(file).prefix[-2:],["--env-file",str(base/".env.local")])
            self.assertFalse((base/".env").exists())

    def test_compose_ignores_external_profiles_and_orphan_cleanup(self):
        docker=start.Docker(Path("compose.yml"))
        with patch.object(docker,"_run",return_value=result()) as run:
            docker.compose(["up","renderer-cpu"],{"COMPOSE_REMOVE_ORPHANS":"true","COMPOSE_PROFILES":"*"})
            env=run.call_args.args[1]
            self.assertEqual(env["COMPOSE_REMOVE_ORPHANS"],"false")
            self.assertEqual(env["COMPOSE_PROFILES"],"")

    def test_candidate_order_and_explicit_device(self):
        nodes=[("/dev/dri/renderD128",44,"amd"),("/dev/dri/renderD129",109,"intel")]
        q=start.candidates("auto",True,False,False,drm_nodes=nodes)
        self.assertEqual([x.service for x in q],["renderer-nvidia","renderer-drm","renderer-drm"])
        self.assertEqual(q[1].env["RENDER_GROUP_ID"],"44")
        self.assertEqual(q[1].env["MAP_AUTO_DRM_VENDOR"],"amd")
        q=start.candidates("intel",True,False,False,drm_nodes=nodes)
        self.assertEqual([x.vendor for x in q],["intel"])
        q=start.candidates("auto",True,False,False,drm_device=nodes[0][0],drm_nodes=nodes[:1])
        self.assertEqual([x.service for x in q],["renderer-drm"])
        self.assertEqual(start.enumerate_drm(False,None,None),[])
        with self.assertRaises(start.LaunchError):
            start.enumerate_drm(False,"/dev/mem",44)
        with self.assertRaises(start.LaunchError):
            start.enumerate_drm(False,nodes[0][0],None)
        self.assertEqual(start.enumerate_drm(False,nodes[0][0],44),[(nodes[0][0],44,None)])

    def test_wslg_is_opt_in(self):
        q=start.candidates("auto",True,True,False,drm_nodes=[],wslg_ready=True)
        self.assertEqual([x.service for x in q],["renderer-nvidia"])
        q=start.candidates("auto",True,True,True,drm_nodes=[],wslg_ready=True)
        self.assertEqual([x.service for x in q],["renderer-nvidia","renderer-wslg"])
        q=start.candidates("wslg-gl",True,True,False,drm_nodes=[],wslg_ready=True)
        self.assertEqual([x.service for x in q],["renderer-wslg"])
        with self.assertRaises(start.LaunchError):
            start.candidates("wslg-gl",False,True,False,drm_nodes=[],wslg_ready=False)

    def test_auto_fallback_and_strict_preserve_running_services(self):
        choices=start.candidates("auto",False,False,False,drm_nodes=[])
        fake=FakeDocker(active=["renderer","db"],outcomes=[(False,"no GPU")])
        self.assertEqual(start.choose(fake,choices,"auto",False).service,"renderer-cpu")
        self.assertEqual(fake.active,{"renderer","db"})
        self.assertEqual(fake.calls[0][0],"probe")
        fake=FakeDocker(active=["renderer","db"],outcomes=[(False,"no GPU")])
        with self.assertRaises(start.LaunchError):
            start.choose(fake,choices,"auto",True)
        self.assertEqual(fake.active,{"renderer","db"})
        fake=FakeDocker(active=["renderer","db"])
        self.assertEqual(start.choose(fake,[],"cpu",False).service,"renderer-cpu")
        self.assertEqual(fake.calls,[])

    def test_select_successful_drm_after_nvidia_failure(self):
        nodes=[("/dev/dri/renderD128",44,"amd")]
        q=start.candidates("auto",True,False,False,drm_nodes=nodes)
        fake=FakeDocker(outcomes=[(False,"no NVIDIA runtime"),(True,"actual AMD")])
        got=start.choose(fake,q,"auto",True)
        self.assertEqual(got.service,"renderer-drm")
        self.assertEqual(got.env["MAP_AUTO_DRM_VENDOR"],"amd")

    def test_switch_stops_only_old_renderer_and_keeps_db(self):
        fake=FakeDocker(active=["renderer","db","importer"])
        selected=start.Candidate("renderer-drm","AMD","amd",{"RENDER_GROUP_ID":"44"})
        start.launch(fake,selected)
        self.assertEqual(fake.active,{"renderer-drm","db","importer"})
        cmds=[c[0] for c in fake.calls]
        self.assertIn(("--profile","*","stop","renderer"),cmds)
        up=next(c for c in cmds if "up" in c)
        self.assertEqual(up[-1],"renderer-drm")
        self.assertNotIn("--profile",up)
        self.assertNotIn("down",sum((list(c) for c in cmds),[]))
        self.assertNotIn("-v",sum((list(c) for c in cmds),[]))

    def test_failed_switch_restores_existing_container_not_recreates(self):
        fake=FakeDocker(active=["renderer-nvidia","db"],up_code=1)
        with self.assertRaises(start.LaunchError):
            start.launch(fake,start.CPU)
        self.assertEqual(fake.active,{"renderer-nvidia","db"})
        cmds=[c[0] for c in fake.calls]
        self.assertIn(("--profile","*","stop","renderer-cpu"),cmds)
        self.assertIn(("--profile","*","start","renderer-nvidia"),cmds)

    def test_stop_failure_no_new_up_and_restore_previous(self):
        fake=FakeDocker(active=["renderer","db"],stop_code=1)
        with self.assertRaises(start.LaunchError):
            start.launch(fake,start.CPU)
        self.assertEqual(fake.active,{"renderer","db"})
        self.assertFalse(any("up" in c[0] for c in fake.calls))

    def test_explicit_stop_leaves_db_and_never_deletes_volumes(self):
        fake=FakeDocker(active=["renderer-drm","db","importer"])
        start.stop_renderers(fake)
        self.assertEqual(fake.active,{"db","importer"})
        cmds=[c[0] for c in fake.calls]
        self.assertIn(("--profile","*","stop","renderer-drm"),cmds)
        self.assertFalse(any("down" in c or "rm" in c or "up" in c for c in cmds))

    def test_large_import_disk_probe_and_exact_oneoff(self):
        class DiskDocker(FakeDocker):
            def compose(self,args,env=None,capture=True,timeout=None):
                if args==["exec","-T","db","df","-Pk","/var/lib/postgresql/data"]:
                    self.calls.append((tuple(args),env))
                    return result(stdout="Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/test 30000000 100 20000000 1% /var/lib/postgresql/data\n")
                if "run" in args and "importer" in args:
                    self.import_timeout=timeout
                return super().compose(args,env,capture,timeout)
        server=FakeDocker(active=["db"])
        importer=DiskDocker(active=["db"])
        self.assertEqual(start.regional_limits({"services":{"importer":{"environment":{"OSM_MAX_PBF_GIB":"128","OSM_JOB_TIMEOUT_SECS":"43200"}}}}),(True,43200))
        start.import_region(server,importer,large_import=True,import_seconds=43200)
        cmds=[c[0] for c in importer.calls]
        run=next(c for c in cmds if "run" in c and "importer" in c)
        self.assertIn("MAP_PG_FREE_BYTES=20480000000",run)
        self.assertTrue(run[run.index("--name")+1].startswith("map-region-import-"))
        self.assertEqual(importer.import_timeout,43500)
        self.assertLess(cmds.index(("exec","-T","db","df","-Pk","/var/lib/postgresql/data")),cmds.index(run))
        self.assertFalse(any("up" in c[0] or "stop" in c[0] for c in server.calls))
        self.assertEqual(importer.active,{"db"})
        with self.assertRaises(start.LaunchError):
            start.import_region(server,FakeDocker(active=["db"]),large_import=True)
        for cfg in ({"OSM_MAX_PBF_GIB":"513"},{"OSM_JOB_TIMEOUT_SECS":"604801"},{"OSM_NODE_STORE":"unknown"}):
            with self.assertRaises(start.LaunchError):start.regional_limits({"services":{"importer":{"environment":cfg}}})

    def test_regional_server_never_imports_and_keeps_db(self):
        fake=FakeDocker(active=["renderer-cpu","db"])
        start.launch(fake,start.CPU)
        cmds=[c[0] for c in fake.calls]
        self.assertFalse(any("importer" in c or "stop" in c or "run" in c for c in cmds))
        self.assertEqual(fake.active,{"renderer-cpu","db"})

    def test_import_only_refuses_running_renderer_without_touching_importer(self):
        server=FakeDocker(active=["renderer-nvidia","db"])
        importer=FakeDocker(active=["db"])
        with self.assertRaises(start.LaunchError):
            start.import_region(server,importer)
        self.assertEqual(server.active,{"renderer-nvidia","db"})
        self.assertEqual(importer.calls,[])

    def test_main_import_only_uses_same_compose_and_never_probes_gpu(self):
        docker=FakeDocker(active=["db"])
        old=docker.compose
        def compose(args,*a,**kw):
            if args[0]=="config":return result(stdout=json.dumps({"services":{"db":{},"importer":{"environment":{}}}}))
            return old(args,*a,**kw)
        docker.compose=compose
        with (patch.object(start,"Docker",return_value=docker) as factory,
              patch.object(start,"daemon_facts") as probe,
              patch.object(start,"choose") as choose):
            self.assertEqual(start.main(["--example","--import-only"]),0)
        factory.assert_called_once()
        self.assertEqual(factory.call_args.args[0].name,"compose.yml")
        self.assertEqual(factory.call_args.args[0].parent.name,"examples")
        probe.assert_not_called();choose.assert_not_called()
        self.assertIn((("build","importer"),None),docker.calls)
        run=next(c[0] for c in docker.calls if "run" in c[0] and "importer" in c[0])
        self.assertEqual(run[-2:],("importer","manual"))
        self.assertFalse(any("up" in c[0] and "renderer" in c[0] for c in docker.calls))

    def test_manual_legacy_source_absolute_relative_and_explicit(self):
        def config(value, **extra):
            return {"services":{"importer":{"environment":{"RMS_LEGACY_OSM_PBF":value,**extra}}}}
        with TemporaryDirectory() as td:
            root=Path(td); example=root/"examples"
            file=root/"regional data"/"test.osm.pbf"
            # Does not open or require a host file: daemon may be remote.
            self.assertEqual(start.manual_legacy_source(config(str(file)),example),
                {"MAP_PBF_DIRECTORY":str(file.parent),"MAP_PBF_FILE":file.name,"OSM_PBF":""})
            self.assertEqual(start.manual_legacy_source(config("../regional data/test.osm.pbf"),example),
                {"MAP_PBF_DIRECTORY":str(file.parent),"MAP_PBF_FILE":file.name,"OSM_PBF":""})
            self.assertEqual(start.manual_legacy_source(config("./store/vector/region.osm.pbf"),example),{})
            self.assertEqual(start.manual_legacy_source(config(str(file),MAP_PBF_FILE="other.osm.pbf"),example),{})
            self.assertEqual(start.manual_legacy_source(config(str(file),RMS_PBF_CUSTOM_DIR=td),example),{})
            self.assertEqual(start.manual_legacy_source(config(""),example),{})
            for invalid in ("bad.zip","source.osm.pbf/","evil\nname.osm.pbf"):
                with self.assertRaises(start.LaunchError):
                    start.manual_legacy_source(config(invalid),example)

    def test_manual_import_remaps_legacy_source_before_db_and_preserves_preflight(self):
        docker=FakeDocker(active=["db"]);docker.source_env={}
        with TemporaryDirectory() as td:
            file=Path(td)/"test.osm.pbf"
            initial={"services":{"importer":{"environment":{
                "RMS_LEGACY_OSM_PBF":str(file),"OSM_MAX_PBF_GIB":"4","OSM_NODE_STORE":"flat"}}}}
            mapped={"services":{"importer":{"environment":{
                "MAP_PBF_FILE":file.name,"RMS_PBF_CUSTOM_DIR":td,"OSM_MAX_PBF_GIB":"4","OSM_NODE_STORE":"flat"}}}}
            old=docker.compose; observed=[]
            def compose(args,*a,**kw):
                observed.append((tuple(args),dict(docker.source_env)))
                if args[0]=="config":return result(stdout=json.dumps(mapped if docker.source_env else initial))
                if args[0]=="exec":return result(stdout="Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/test 4194304 1 3145728 1% /var/lib/postgresql/data\n")
                return old(args,*a,**kw)
            docker.compose=compose
            with patch.object(start,"Docker",return_value=docker):
                self.assertEqual(start.main(["--example","--import-only","--skip-build"]),0)
            self.assertEqual(observed[0][1],{})
            self.assertEqual(observed[1][1],{"MAP_PBF_DIRECTORY":td,"MAP_PBF_FILE":file.name,"OSM_PBF":""})
            run=next(c[0] for c in observed if c[0][0]=="run")
            self.assertIn("MAP_PG_FREE_BYTES="+str(3145728*1024),run)
            self.assertEqual(run[-2:],("importer","manual"))
            self.assertTrue(all(c[1]==observed[1][1] for c in observed[1:]))

    def test_fresh_setup_only_empty_store_and_valid_prior_pointer(self):
        with TemporaryDirectory() as td:
            root=Path(td);cfg={"services":{"renderer":{"volumes":[{"type":"bind","source":td,"target":"/generations"}]}}}
            (root/".gitkeep").touch();self.assertTrue(start.fresh_region_required(cfg))
            (root/"existing").mkdir()
            with self.assertRaises(start.LaunchError):start.fresh_region_required(cfg)
            (root/"existing").rmdir();g="abcdef0123456789";(root/g).mkdir();(root/"active").write_text(g)
            self.assertFalse(start.fresh_region_required(cfg))
            (root/"active").write_text("invalid")
            with self.assertRaises(start.LaunchError):start.fresh_region_required(cfg)
            self.assertTrue((root/g).is_dir())

    def test_fresh_setup_import_only_auto_and_default_readiness(self):
        server=FakeDocker(active=["db"]);importer=FakeDocker(active=["db"])
        start.import_region(server,importer,fresh_only=True)
        run=next(c[0] for c in importer.calls if "run" in c[0]);self.assertIn("IMPORT_MODE=auto",run)
        server.compose=lambda *a,**k:result(stdout=json.dumps({"default_project":"example-tegola-base","projects":[{"id":"example-tegola-base"}]}))
        start.verify_fresh_default(server,start.CPU)
        server.compose=lambda *a,**k:result(stdout=json.dumps({"default_project":None,"projects":[]}))
        with self.assertRaises(start.LaunchError):start.verify_fresh_default(server,start.CPU)

    def test_one_command_setup_uses_unified_dependency_without_separate_import(self):
        docker=FakeDocker(active=["db"])
        with TemporaryDirectory() as td:
            mount={"type":"bind","source":td,"target":"/generations"}
            config={"services":{"renderer":{"volumes":[mount]},"renderer-cpu":{"environment":{"MAP_TEGOLA_EXAMPLE_BOOTSTRAP":"1"}},"importer":{"image":"importer:test","environment":{},"volumes":[mount]}}}
            old=docker.compose
            def sc(args,*a,**kw):return result(stdout=json.dumps(config)) if "config" in args else old(args,*a,**kw)
            docker.compose=sc
            with (patch.object(start,"Docker",return_value=docker) as factory,patch.object(start,"daemon_facts",return_value=(False,True)),patch.object(start,"fresh_region_required",return_value=True),patch.object(start,"selection_from_config",return_value=("cpu",False,"auto")),patch.object(start,"candidates",return_value=[start.CPU]),patch.object(start,"renderer_images",return_value={"cpu":"cpu:test"}),patch.object(start,"ensure_image"),patch.object(start,"local_image_id",return_value="sha256:"+"0"*64),patch.object(start,"choose",return_value=start.CPU),patch.object(start,"launch") as launch,patch.object(start,"verify_fresh_default") as verify):
                self.assertEqual(start.main(["--example","--setup","--mode","cpu"]),0)
            factory.assert_called_once();launch.assert_called_once_with(docker,start.CPU,wait_seconds=12000);verify.assert_called_once_with(docker,start.CPU)
            self.assertFalse(any("run" in c[0] and "importer" in c[0] for c in docker.calls))

    def test_store_selection_token_and_ordered_preflight_restart(self):
        import base64
        path="store:data/region ' & новое.osm.pbf"
        token=start.store_selection_id(path,None);self.assertEqual(base64.urlsafe_b64decode(token+"="*((-len(token))%4)).decode(),path)
        self.assertRegex(token,r"^[A-Za-z0-9_-]+$")
        for bad in (";x","x=","x"*1385):
            with self.assertRaises(start.LaunchError):start.store_selection_id(None,bad)
        fake=FakeDocker(active=["renderer-cpu","db"]);start.preflight_store_selection(fake);start.launch(fake,start.CPU,restart_for_selection=True)
        calls=[c[0] for c in fake.calls];self.assertLess(calls.index(("run","--rm","--no-deps","-T","importer","check-store")),calls.index(("--profile","*","stop","renderer-cpu")))
        self.assertEqual(fake.active,{"renderer-cpu","db"})
        failed=FakeDocker(active=["renderer-cpu","db"]);failed.compose=lambda *a,**kw:result(1)
        with self.assertRaises(start.LaunchError):start.preflight_store_selection(failed)
        self.assertEqual(failed.active,{"renderer-cpu","db"})

    def test_store_selection_main_propagates_only_token_and_uses_same_compose(self):
        docker=FakeDocker(active=["renderer-cpu","db"]);docker.source_env={}
        config={"services":{"renderer":{"environment":{}},"renderer-cpu":{"environment":{}},"importer":{"image":"importer:test","environment":{}}}}
        old=docker.compose
        def compose(args,*a,**kw):return result(stdout=json.dumps(config)) if "config" in args else old(args,*a,**kw)
        docker.compose=compose
        with (patch.object(start,"Docker",return_value=docker),patch.object(start,"daemon_facts",return_value=(False,True)),patch.object(start,"selection_from_config",return_value=("cpu",False,"auto")),patch.object(start,"candidates",return_value=[start.CPU]),patch.object(start,"renderer_images",return_value={"cpu":"cpu:test"}),patch.object(start,"ensure_image"),patch.object(start,"local_image_id",return_value="sha256:"+"0"*64),patch.object(start,"choose",return_value=start.CPU)):
            self.assertEqual(start.main(["--example","--pbf-store","store:data/region.osm.pbf","--mode","cpu"]),0)
        self.assertEqual(docker.source_env,{"MAP_PBF_STORE_ID":start.store_selection_id("store:data/region.osm.pbf",None),"MAP_PBF_FILE":"","MAP_PBF_DIRECTORY":"","OSM_PBF":""})
        calls=[c[0] for c in docker.calls];self.assertIn(("run","--rm","--no-deps","-T","importer","check-store"),calls)
        self.assertFalse(any(c and c[-1]=="manual" for c in calls));self.assertEqual(docker.active,{"renderer-cpu","db"})

    def test_same_renderer_does_not_stop(self):
        fake=FakeDocker(active=["renderer-cpu","db"])
        start.launch(fake,start.CPU)
        self.assertEqual(fake.active,{"renderer-cpu","db"})
        self.assertFalse(any("stop" in c[0] for c in fake.calls))

    def test_probe_uses_oneoff_without_importer_ports_and_cleanup_only_own_name(self):
        docker=start.Docker(Path("compose.yml"))
        cand=start.Candidate("renderer-nvidia","NVIDIA","nvidia")
        with patch.object(docker,"compose",return_value=evidence()) as run:
            self.assertTrue(docker.actual_probe(cand)[0])
            args=run.call_args.args[0]
            self.assertEqual(args[:4],["run","--rm","--no-deps","-T"])
            self.assertEqual(args[-2:],["renderer-nvidia","--gpu-info"])
            self.assertNotIn("--service-ports",args)
        with (patch.object(docker,"compose",side_effect=subprocess.TimeoutExpired("probe",90)) as run,
              patch.object(docker,"cli",return_value=result()) as cleanup):
            self.assertFalse(docker.actual_probe(cand)[0])
            created=run.call_args.args[0][run.call_args.args[0].index("--name")+1]
            self.assertTrue(created.startswith("map-gpu-probe-"))
            self.assertEqual(cleanup.call_args.args[0],["rm","-f",created])

    def image_config(self):
        services={key:{"image":"wgpu:test"} for key in start.RENDERERS}
        services["renderer"]["environment"]={"MAP_REQUIRE_HARDWARE_GPU":"0"}
        services["renderer-cpu"]["image"]="cpu:test"
        services["renderer-cuda"]["image"]="cuda:test"
        return {"services":services}

    def image_docker(self, initial=None, outcomes=()):
        config=self.image_config();names=start.renderer_images(config)
        class Images(FakeDocker):
            def __init__(self):
                super().__init__(outcomes=outcomes);self.images=dict(initial or {})
            def cli(self,args,**kw):
                self.calls.append((tuple(args),None))
                if args[:2]==["image","inspect"]:
                    if args[3]=="{{json .Config}}":
                        return result(stdout=json.dumps({"Entrypoint":["/usr/local/bin/map-entrypoint"],"Env":["MAP_RENDERER=auto"]}))
                    name=args[-1]
                    return result(stdout=self.images[name]) if name in self.images else result(1,stderr="No such image")
                if args[:2]==["image","tag"]:
                    self.images[args[-1]]=args[-2];return result()
                return result()
            def compose(self,args,*a,**kw):
                if "config" in args:return result(stdout=json.dumps(config))
                if args[0]=="build":self.images[names[start.image_family(args[-1])]]="sha256:"+"1"*64
                return super().compose(args,*a,**kw)
        return Images(),names

    def test_main_builds_once_and_probe_only_never_switches(self):
        fake,_=self.image_docker(outcomes=[(True,"actual NVIDIA")])
        with (patch.object(start,"Docker",return_value=fake),
              patch.object(start,"daemon_facts",return_value=(False,True)),
              patch.object(start,"candidates",return_value=[start.Candidate("renderer-nvidia","NVIDIA","nvidia")])):
            self.assertEqual(start.main(["--example","--probe-only"]),0)
        builds=[c[0] for c in fake.calls if c[0]!= "probe" and "build" in c[0]]
        self.assertEqual(builds,[("build","renderer")])
        self.assertFalse(any(c[0]!="probe" and ("up" in c[0] or "stop" in c[0]) for c in fake.calls))

    def test_independent_tags_reuse_and_retag_only_missing(self):
        old="sha256:"+"2"*64;cuda="sha256:"+"3"*64
        fake,names=self.image_docker({"wgpu:test":old,"cuda:test":cuda})
        start.ensure_image(fake,names,"renderer-cpu",no_build=True)
        self.assertEqual(fake.images,{"wgpu:test":old,"cpu:test":old,"cuda:test":cuda})
        self.assertEqual(sum(c[0][:2]==("image","tag") for c in fake.calls),1)
        fake.calls.clear();start.ensure_image(fake,names,"renderer-cpu",no_build=True)
        self.assertFalse(any("build" in c[0] or "tag" in c[0] for c in fake.calls))
        start.ensure_image(fake,names,"renderer-cpu",force_build=True)
        self.assertEqual(fake.images["wgpu:test"],old)
        self.assertEqual(fake.images["cuda:test"],cuda)
        self.assertNotEqual(fake.images["cpu:test"],old)
        self.assertEqual([c[0] for c in fake.calls if "build" in c[0]],[("build","renderer-cpu")])

    def test_no_build_cannot_build_or_retag_cuda(self):
        fake,names=self.image_docker({"cpu:test":"sha256:"+"2"*64})
        with self.assertRaises(start.LaunchError):start.ensure_image(fake,names,"renderer-cuda",no_build=True)
        self.assertFalse(any("build" in c[0] or "tag" in c[0] for c in fake.calls))
        fake,names=self.image_docker()
        with self.assertRaises(start.LaunchError):start.ensure_image(fake,names,"renderer-cpu",no_build=True)
        self.assertFalse(any("build" in c[0] or "tag" in c[0] for c in fake.calls))

    def test_legacy_standard_tag_migration_and_collision(self):
        old="sha256:"+"4"*64
        fake,names=self.image_docker({"map-tile-render-gpu:local":old})
        start.ensure_image(fake,names,"renderer-nvidia",no_build=True)
        self.assertEqual(fake.images["wgpu:test"],old)
        self.assertEqual(fake.images["map-tile-render-gpu:local"],old)
        bad=self.image_config();bad["services"]["renderer-cpu"]["image"]="wgpu:test"
        with self.assertRaises(start.LaunchError):start.renderer_images(bad)

    def test_release_pull_verifies_labels_and_never_retags(self):
        version="v1.2.3-rc.1";env=start.release_environment(version)
        name=env["MAP_CUDA_IMAGE"]
        self.assertEqual(name,"ghcr.io/uia-zyx/rust-map-studio:cuda-v1.2.3-rc.1")
        self.assertEqual(env["MAP_IMPORTER_IMAGE"],"ghcr.io/uia-zyx/rust-map-studio:importer-v1.2.3-rc.1")
        image={"Architecture":"amd64","Os":"linux","Config":{"Labels":{
            "org.opencontainers.image.source":start.RELEASE_SOURCE,"org.opencontainers.image.version":version,
            "org.opencontainers.image.revision":"a"*40,"org.rustmap.family":"cuda"}}}
        fake=FakeDocker()
        with patch.object(fake,"cli",create=True,side_effect=[result(),result(stdout=json.dumps(image))]) as docker:
            start.pull_release_image(fake,name,"cuda",version)
            self.assertEqual(docker.call_args_list[0].args[0],["pull",name])
            self.assertFalse(any("tag" in call.args[0] or "build" in call.args[0] for call in docker.call_args_list))
        image["Config"]["Labels"]["org.rustmap.family"]="standard"
        with patch.object(fake,"cli",create=True,side_effect=[result(),result(stdout=json.dumps(image))]):
            with self.assertRaises(start.LaunchError):start.pull_release_image(fake,name,"cuda",version)
        with patch.object(fake,"cli",create=True) as docker:
            with self.assertRaises(start.LaunchError):start.pull_release_image(fake,"old:local","cuda",version)
            docker.assert_not_called()

    def test_main_release_cpu_never_builds_and_overrides_compose_images(self):
        version="v1.2.3";env=start.release_environment(version)
        cfg=self.image_config()
        for service in start.RENDERERS:
            family=start.image_family(service);cfg["services"][service]["image"]=env[f"MAP_{family.upper()}_IMAGE"]
        fake=FakeDocker(active=["db"])
        original=fake.compose
        def compose(args,*a,**kw):
            if "config" in args:return result(stdout=json.dumps(cfg))
            return original(args,*a,**kw)
        fake.compose=compose
        with (patch.object(start,"Docker",return_value=fake),
              patch.object(start,"daemon_facts",return_value=(False,True)),
              patch.object(start,"pull_release_image") as pull,
              patch.object(start,"ensure_image") as local):
            self.assertEqual(start.main(["--mode","cpu","--release",version]),0)
        self.assertEqual(fake.release_env,env)
        pull.assert_called_once_with(fake,env["MAP_CPU_IMAGE"],"cpu",version)
        local.assert_not_called()
        self.assertFalse(any("build" in c[0] for c in fake.calls))
        self.assertTrue(any("up" in c[0] and "--no-build" in c[0] for c in fake.calls))

    def test_guided_menu_and_safe_url(self):
        with patch("builtins.input",side_effect=["2","3"]):
            self.assertEqual(start.guided_arguments(),["--example","--mode","wgpu","--open"])
        cfg=self.image_config();cfg["services"]["renderer-cpu"]["ports"]=[{"target":8080,"published":"8082","host_ip":"0.0.0.0"}]
        self.assertEqual(start.ready_ui_url(cfg,start.CPU),"http://127.0.0.1:8082/")
        cfg["services"]["renderer-cpu"]["ports"][0]["host_ip"]="http://not-a-host"
        self.assertIsNone(start.ready_ui_url(cfg,start.CPU))
        self.assertEqual(start.selection_from_config(cfg,"wgpu",False),("auto",True,"auto"))

    def test_browser_only_after_local_ready_health(self):
        fake,_=self.image_docker()
        cfg=self.image_config();cfg["services"]["renderer-cpu"]["ports"]=[{"target":8080,"published":"8082","host_ip":"127.0.0.1"}]
        response=type("Response",(),{"status":200,"read":lambda self,n:b'{"status":"ok","backend":"cpu"}'})()
        with (patch.object(fake,"cli",return_value=result(stdout="unix:///var/run/docker.sock")),
              patch.object(start.http.client,"HTTPConnection") as conn,
              patch.object(start.webbrowser,"open",return_value=True) as opened,
              patch.dict(start.os.environ,{},clear=True)):
            conn.return_value.getresponse.return_value=response
            start.open_ready_ui(fake,cfg,start.CPU)
            conn.return_value.request.assert_called_once_with("GET","/healthz")
            opened.assert_called_once_with("http://127.0.0.1:8082/")
            opened.reset_mock();response.status=503
            start.open_ready_ui(fake,cfg,start.CPU)
            opened.assert_not_called()
        with (patch.object(fake,"cli",return_value=result(stdout="ssh://remote")),
              patch.object(start.webbrowser,"open") as opened):
            start.open_ready_ui(fake,cfg,start.CPU)
            opened.assert_not_called()


if __name__=="__main__":
    unittest.main()
