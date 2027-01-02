"""Actual Compose configuration validation without a daemon/device.

Usage: python3 tests/compose_profiles_smoke.py docker compose
or point it at a standalone official docker-compose CLI.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

root=Path(__file__).resolve().parents[1]
cli=sys.argv[1:] or ["docker","compose"]
env=dict(os.environ,MAP_RENDER_IMAGE="map-profile-smoke:test",MAP_CPU_IMAGE="map-cpu-smoke:test",
         MAP_RENDERER="auto",MAP_OBLIQUE_BACKEND="cpu",MAP_GPU_BACKEND="vulkan",MAP_GPU_VENDOR="any",
         MAP_REQUIRE_HARDWARE_GPU="0",MAP_GPU_DEVICE="/dev/null:/dev/null",
         MAP_SOURCE_REVISION="compose-proof", MAP_POSTGIS_POOL="0", MAP_MVT_ENABLE="1",
         MAP_TEGOLA_ACTIVATION="1", MAP_TEGOLA_HELPER_WORKERS="2", MAP_TEGOLA_MAX_WORKERS="3", MAP_POSTGIS_AUTO_BATCH="0",
         MAP_RENDER_MAX_ACTIVE="3", MAP_RENDER_MAX_QUEUED="11",
         RENDER_GROUP_ID="44",VIDEO_GROUP_ID="44",
         MAP_DRM_DEVICE="/dev/dri/renderD129",MAP_AUTO_DRM_VENDOR="intel",
         DISPLAY=":0",MAP_WSLG_GPU_NAME="NVIDIA")
env.update(REGION_PG_SHM_SIZE="192m", REGION_PG_SHARED_BUFFERS="192MB",
           REGION_PG_EFFECTIVE_CACHE_SIZE="2GB", REGION_PG_WORK_MEM="6MB",
           REGION_PG_MAINTENANCE_WORK_MEM="96MB", REGION_PG_RANDOM_PAGE_COST="2.5",
           REGION_PG_EFFECTIVE_IO_CONCURRENCY="8")
env.pop("MAP_WGPU_IMAGE",None)
env.pop("MAP_CACHE_HOST_DIR",None)
env.pop("MAP_PARENT_CACHE_HOST_DIR",None)
env.pop("COMPOSE_PROFILES",None)
env.pop("COMPOSE_PROJECT_NAME",None)
env.pop("IMPORT_MODE",None)
env.pop("MAP_PBF_STORE_ID",None)
env.pop("MAP_SHARED_DATA_HOST_DIR",None)
# Non-secret dummy interpolation values. Compose config does not create paths.
env.update(OSM_PBF="C:/GIS with spaces/region.osm.pbf",POSTGRES_PASSWORD="compose-config-only",MAP_READER_PASSWORD="compose-config-only-password",MAP_CUDA_IMAGE="map-cuda-smoke:test",MAP_CPU_THREADS="3")

def project_dir(file):
    return file.parent.parent if file.parent.name=="import" and file.parent.parent.name=="examples" else file.parent
def compose_prefix(file):
    return [*cli,"--project-directory",str(project_dir(file)),"-f",str(file)]
def config(file,*args):
    return json.loads(subprocess.check_output([*compose_prefix(file),*args,
                                              "config","--format","json"],
                                             cwd=project_dir(file),env=env,text=True))
def active_service_names(file,*args):
    return set(subprocess.check_output([*compose_prefix(file),*args,
                                        "config","--services"],
                                       cwd=project_dir(file),env=env,text=True).splitlines())
def environment(service):
    raw=service["environment"]
    return dict(v.split("=",1) for v in raw) if isinstance(raw,list) else raw
# Compose 2.39 omits false create_host_path in JSON but keeps the explicit
# bind object; true is serialized, and missing bind still fails the oracle.
def device_mappings(service):
    # Compose 2.24 serializes mappings as strings; newer Compose Go models
    # output source/target/permissions objects in config --format json.
    # Compare exact effective paths and permissions rather than JSON shape.
    # https://github.com/compose-spec/compose-go/blob/main/types/types.go
    mappings=[]
    for value in service.get("devices", []):
        if isinstance(value,str):
            parts=value.split(":")
            assert len(parts) in (2,3) and parts[0] and parts[1], value
            source,target=parts[:2]
            permissions=parts[2] if len(parts)==3 else "rwm"
        else:
            assert isinstance(value,dict), value
            assert set(value)<= {"source","target","permissions"}, value
            source=value.get("source")
            target=value.get("target") or source
            permissions=value.get("permissions") or "rwm"
        assert isinstance(source,str) and source and isinstance(target,str) and target, value
        assert isinstance(permissions,str) and permissions and set(permissions)<=set("rwm"), value
        assert len(set(permissions))==len(permissions), value
        mappings.append((source,target,"".join(sorted(permissions))))
    return mappings

# Regression fixture for both CLI JSON representations and explicit mode.
expected=[("/dev/dri/renderD129","/dev/dri/renderD129","mrw")]
assert device_mappings({"devices":["/dev/dri/renderD129:/dev/dri/renderD129"]})==expected
assert device_mappings({"devices":["/dev/dri/renderD129:/dev/dri/renderD129:rwm"]})==expected
assert device_mappings({"devices":[{"source":"/dev/dri/renderD129","target":"/dev/dri/renderD129","permissions":"rwm"}]})==expected
assert device_mappings({"devices":[{"source":"/dev/dri/renderD129","target":"/dev/dri/renderD129","permissions":"r"}]})!=expected
print("Compose CLI:",subprocess.check_output([*cli,"version","--short"],text=True).strip())

def validate(root_dir,example):
    file=root_dir/"compose.yml"
    default=config(file)["services"]
    expected={"renderer","db","importer"} if example else {"renderer"}
    assert active_service_names(file)==expected
    assert environment(default["renderer"])["MAP_RENDERER"]=="auto"
    assert environment(default["renderer"])["MAP_SOURCE_REVISION"]=="compose-proof"
    assert environment(default["renderer"])["MAP_POSTGIS_POOL"]=="0"
    assert environment(default["renderer"])["MAP_MVT_ENABLE"]=="1"
    # Existing base hardware mapping remains exactly as documented (root
    # only); profiled CPU/NVIDIA never inherit the host device or group.
    if example:
        assert not default["renderer"].get("devices") and not default["renderer"].get("group_add")
    else:
        assert device_mappings(default["renderer"])==[("/dev/null","/dev/null","mrw")]
        assert [str(group) for group in default["renderer"]["group_add"]]==["44"]
    all_services=config(file,"--profile","*")["services"]
    profiles={"renderer-cpu":"cpu","renderer-nvidia":"gpu-nvidia",
              "renderer-drm":"gpu-drm","renderer-wslg":"gpu-wslg"}
    assert "renderer-cuda" in all_services
    if "renderer-cuda" in all_services:
        expected_cuda={"renderer-cuda"}
        cuda=all_services["renderer-cuda"]
        assert cuda["profiles"]==["gpu-cuda"]
        assert cuda["image"]=="map-cuda-smoke:test" and cuda["build"]["target"]=="cuda"
        assert cuda["ports"]==default["renderer"]["ports"]
        assert not cuda.get("devices") and not cuda.get("privileged",False)
        assert environment(cuda)["MAP_RENDERER"]=="cuda"
        assert environment(cuda)["MAP_REQUIRE_HARDWARE_GPU"]=="1"
        assert environment(cuda)["MAP_GPU_VENDOR"]=="nvidia"
        assert environment(cuda)["MAP_OBLIQUE_BACKEND"]=="cpu"
        # CUDA compute remains strict while 3D can use CPU or physical graphics.
        # Verify unset default and explicit strict WGPU with the real Compose CLI.
        override=env.pop("MAP_OBLIQUE_BACKEND")
        try:
            auto_cuda=config(file,"--profile","gpu-cuda")["services"]["renderer-cuda"]
            assert environment(auto_cuda)["MAP_OBLIQUE_BACKEND"]=="auto"
            assert environment(auto_cuda)["MAP_REQUIRE_HARDWARE_GPU"]=="1"
            env["MAP_OBLIQUE_BACKEND"]="wgpu"
            strict_cuda=config(file,"--profile","gpu-cuda")["services"]["renderer-cuda"]
            assert environment(strict_cuda)["MAP_OBLIQUE_BACKEND"]=="wgpu"
            assert environment(strict_cuda)["MAP_REQUIRE_HARDWARE_GPU"]=="1"
        finally:
            env["MAP_OBLIQUE_BACKEND"]=override
        assert "graphics" in environment(cuda)["NVIDIA_DRIVER_CAPABILITIES"].split(",")
        drivers=cuda["deploy"]["resources"]["reservations"]["devices"]
        assert len(drivers)==1 and drivers[0]["driver"]=="nvidia" and drivers[0]["count"] in ("all",-1)
    else:
        expected_cuda=set()
        assert not example
    assert set(all_services)==expected|profiles.keys()|expected_cuda|({"file-importer"} if example else set())
    for service,profile in profiles.items():
        renderer=all_services[service]
        assert renderer["profiles"]==[profile]
        assert default["renderer"]["image"]=="map-profile-smoke:test"
        assert renderer["image"]==("map-cpu-smoke:test" if service=="renderer-cpu" else "map-profile-smoke:test")
        assert renderer["ports"]==default["renderer"]["ports"]
        assert renderer.get("pull_policy")=="never"
        assert environment(renderer)["MAP_OBLIQUE_BACKEND"]==("cpu" if service=="renderer-cpu" else "wgpu")
        assert environment(renderer)["MAP_SOURCE_REVISION"]=="compose-proof"
        assert environment(renderer)["MAP_POSTGIS_POOL"]=="0"
        assert environment(renderer)["MAP_MVT_ENABLE"]=="1"
        assert not renderer.get("privileged",False)
        if example:
            assert set(renderer["depends_on"])=={"db","importer"} and renderer["depends_on"]["db"]["condition"]=="service_healthy" and renderer["depends_on"]["importer"]["condition"]=="service_completed_successfully"
        assert any(v["target"]=="/app/projects" for v in renderer["volumes"])
    for service,spec in all_services.items():
        if not service.startswith("renderer"):continue
        actual=environment(spec)
        assert not any(k.startswith(("MAP_POSTGIS_PARENT_","MAP_POSTGIS_EXACT_","MAP_POSTGIS_QUERY_CACHE_","MAP_POSTGIS_SCENE_CACHE_","MAP_POSTGIS_STRICT_")) for k in actual),service
        assert not any(k.startswith("MAP_POSTGIS_PARENT_") for k in (spec["build"].get("args") or {})),service
        for key in ("MAP_POSTGIS_AUTO_BATCH","MAP_TEGOLA_ACTIVATION","MAP_TEGOLA_HELPER_WORKERS","MAP_TEGOLA_MAX_WORKERS","MAP_SOURCE_REVISION","MAP_RENDER_MAX_ACTIVE","MAP_RENDER_MAX_QUEUED"):
            assert actual[key]==env[key],(service,key,actual[key])
        mounts={v["target"]:v for v in spec["volumes"]}
        for target,folder,ro in (("/app/projects","projects",False),("/app/store/style","style",True),
                                 ("/app/store/vector","vector",True),("/app/store/raster","raster",True),
                                 ("/app/store/data","data",False),
                                 ("/app/store/symbols","symbols",False),("/app/store/cache","cache",False)):
            mount=mounts[target]
            assert mount["type"]=="bind" and Path(mount["source"])==root_dir/"store"/folder
            assert bool(mount.get("read_only",False))==ro and not mount["bind"].get("create_host_path",False)
        if example:
            assert "/data/source.osm.pbf" not in mounts and "/manual-dem" not in mounts
            assert set(spec["depends_on"])=={"db","importer"} and spec["depends_on"]["db"]["condition"]=="service_healthy" and spec["depends_on"]["importer"]["condition"]=="service_completed_successfully"
            mount=mounts["/generations"]
            assert mount["type"]=="bind" and Path(mount["source"])==root_dir/"store/generations"
            assert mount["read_only"] and not mount["bind"].get("create_host_path",False)
    original=env["MAP_TEGOLA_ACTIVATION"]
    try:
        for mode in ("0","1"):
            env["MAP_TEGOLA_ACTIVATION"]=mode
            overridden=config(file,"--profile","*")["services"]
            for service,spec in overridden.items():
                if service.startswith("renderer"):
                    assert environment(spec)["MAP_TEGOLA_ACTIVATION"]==mode,service
                else:
                    assert "MAP_TEGOLA_ACTIVATION" not in environment(spec),service
    finally:env["MAP_TEGOLA_ACTIVATION"]=original
    cpu=all_services["renderer-cpu"]
    assert environment(cpu)["MAP_RENDERER"]=="cpu"
    assert environment(cpu)["MAP_REQUIRE_HARDWARE_GPU"]=="0"
    assert environment(cpu)["MAP_GPU_BACKEND"]=="auto"
    assert not cpu.get("devices") and not cpu.get("group_add")
    for service in ("renderer-nvidia","renderer-drm","renderer-wslg"):
        assert environment(all_services[service])["MAP_RENDERER"]=="gpu"
        assert environment(all_services[service])["MAP_REQUIRE_HARDWARE_GPU"]=="1"
    nvidia=all_services["renderer-nvidia"]
    assert environment(nvidia)["MAP_GPU_VENDOR"]=="nvidia"
    assert environment(nvidia)["MAP_GPU_BACKEND"]=="vulkan"
    reservation=nvidia["deploy"]["resources"]["reservations"]["devices"]
    assert len(reservation)==1 and reservation[0]["driver"]=="nvidia"
    assert reservation[0]["count"] in ("all",-1)
    assert not nvidia.get("devices") and not nvidia.get("group_add")
    drm=all_services["renderer-drm"]
    assert environment(drm)["MAP_GPU_VENDOR"]=="intel"
    assert environment(drm)["MAP_GPU_BACKEND"]=="vulkan"
    assert device_mappings(drm)==[("/dev/dri/renderD129","/dev/dri/renderD129","mrw")]
    assert [str(group) for group in drm["group_add"]]==["44"]
    wsl=all_services["renderer-wslg"]
    assert environment(wsl)["MAP_GPU_VENDOR"]=="nvidia" and environment(wsl)["MAP_GPU_BACKEND"]=="gl"
    assert device_mappings(wsl)==[("/dev/dxg","/dev/dxg","mrw")]
    assert not wsl.get("group_add")
    mounts={v["target"]:v for v in wsl["volumes"]}
    for m in ("/usr/lib/wsl","/tmp/.X11-unix"):
        assert mounts[m]["read_only"] and not mounts[m]["bind"].get("create_host_path",False)
    # Default tags stay independent; explicit WGPU takes precedence over legacy alias.
    saved_images={key:env.pop(key,None) for key in ("MAP_RENDER_IMAGE","MAP_CPU_IMAGE","MAP_WGPU_IMAGE","MAP_CUDA_IMAGE")}
    try:
        normal=config(file,"--profile","*")["services"]
        assert normal["renderer"]["image"]=="map-tile-render-gpu:wgpu-local"
        assert normal["renderer-cpu"]["image"]=="map-tile-render-gpu:cpu-local"
        assert normal["renderer-cuda"]["image"]=="map-tile-render-gpu:cuda-local"
        assert all(normal[k]["image"]==normal["renderer"]["image"] for k in ("renderer-nvidia","renderer-drm","renderer-wslg"))
        env.update(MAP_RENDER_IMAGE="legacy:test",MAP_WGPU_IMAGE="wgpu-explicit:test")
        explicit=config(file,"--profile","*")["services"]
        assert explicit["renderer"]["image"]=="wgpu-explicit:test"
        assert explicit["renderer-cpu"]["image"]=="map-tile-render-gpu:cpu-local"
    finally:
        for key,value in saved_images.items():
            env.pop(key,None)
            if value is not None:env[key]=value
    # Custom cache host path must apply equally to all profiles without changing
    # its writable, non-creating mount boundary or any DB/project mount.
    env["MAP_PARENT_CACHE_HOST_DIR"]="./store/cache-old-path-proof"
    try:
        legacy=config(file,"--profile","*")["services"]
        for service,spec in legacy.items():
            if service.startswith("renderer"):
                mount=next(v for v in spec["volumes"] if v["target"]=="/app/store/cache")
                assert Path(mount["source"])==root_dir/"store/cache-old-path-proof"
        env["MAP_CACHE_HOST_DIR"]="./store/cache-config-proof"

        cache_override=config(file,"--profile","*")["services"]
        for service,spec in cache_override.items():
            if not service.startswith("renderer"):continue
            original={v["target"]:v for v in all_services[service]["volumes"]}
            changed={v["target"]:v for v in spec["volumes"]}
            assert set(original)==set(changed)
            assert Path(changed["/app/store/cache"]["source"])==root_dir/"store/cache-config-proof"
            assert not changed["/app/store/cache"].get("read_only",False)
            assert not changed["/app/store/cache"]["bind"].get("create_host_path",False)
            for target in original:
                if target!="/app/store/cache":assert changed[target]==original[target]
    finally:
        env.pop("MAP_CACHE_HOST_DIR",None)
        env.pop("MAP_PARENT_CACHE_HOST_DIR",None)
    # Daemonless profile validation: only its named alternative plus
    # the default services are enabled. The launcher integration test
    # separately verifies that up targets exactly one renderer.
    for service,profile in {**profiles,"renderer-cuda":"gpu-cuda"}.items():
        selected=active_service_names(file,"--profile",profile)
        assert selected==expected|{service}, (service,selected)
        assert environment(all_services[service])["MAP_CPU_THREADS"]=="3"
    assert environment(default["renderer"])["MAP_CPU_THREADS"]=="3"
    assert environment(default["renderer"])["MAP_RENDER_SOURCE_FANOUT"]=="auto"
    assert environment(default["renderer"])["MAP_POSTGIS_POOL_IDLE_PER_DSN"]=="2"
    prior_active=env.get("MAP_RENDER_MAX_ACTIVE")
    prior_idle=env.get("MAP_POSTGIS_POOL_IDLE_PER_DSN")
    env["MAP_RENDER_MAX_ACTIVE"]="auto";env["MAP_POSTGIS_POOL_IDLE_PER_DSN"]="auto"
    try:
        effective=environment(config(file)["services"]["renderer"])
        assert effective["MAP_RENDER_MAX_ACTIVE"]=="auto" and effective["MAP_POSTGIS_POOL_IDLE_PER_DSN"]=="auto"
    finally:
        if prior_active is None:env.pop("MAP_RENDER_MAX_ACTIVE",None)
        else:env["MAP_RENDER_MAX_ACTIVE"]=prior_active
        if prior_idle is None:env.pop("MAP_POSTGIS_POOL_IDLE_PER_DSN",None)
        else:env["MAP_POSTGIS_POOL_IDLE_PER_DSN"]=prior_idle
    prior_fanout=env.get("MAP_RENDER_SOURCE_FANOUT")
    env["MAP_RENDER_SOURCE_FANOUT"]="4"
    try:
        assert environment(config(file)["services"]["renderer"])["MAP_RENDER_SOURCE_FANOUT"]=="4"
    finally:
        if prior_fanout is None:env.pop("MAP_RENDER_SOURCE_FANOUT")
        else:env["MAP_RENDER_SOURCE_FANOUT"]=prior_fanout
    if example:
        import_file=root_dir/"import/compose.yml"
        import_config=config(import_file)
        imported=import_config["services"]
        serving=config(file)
        # One public Compose starts db, one-shot import/validation and renderer.
        startup=serving["services"]["importer"]
        assert startup["entrypoint"]==["/usr/bin/python3","/app/compose_bootstrap.py"]
        assert startup["depends_on"]["db"]["condition"]=="service_healthy"
        assert startup["restart"]=="no"
        startup_mounts={v["target"]:v for v in startup["volumes"]}
        for namespace in ("vector","raster","data"):
            shared=startup_mounts["/shared-store/"+namespace]
            assert shared["read_only"] and shared["source"]==next(v["source"] for v in default["renderer"]["volumes"] if v["target"]=="/app/store/"+namespace)
        assert environment(startup)["MAP_PBF_STORE_ID"]==""
        env["MAP_SHARED_DATA_HOST_DIR"]="./custom/shared-store-data"
        env["MAP_PBF_STORE_ID"]="c3RvcmU6ZGF0YS9yZWdpb24ucGJm"
        try:
            shared_override=config(file)["services"]
            assert environment(shared_override["importer"])["MAP_PBF_STORE_ID"]==env["MAP_PBF_STORE_ID"]
            source=next(v["source"] for v in shared_override["importer"]["volumes"] if v["target"]=="/shared-store/data")
            assert source==next(v["source"] for v in shared_override["renderer"]["volumes"] if v["target"]=="/app/store/data")
            assert Path(source)==root_dir/"custom/shared-store-data"
        finally:
            env.pop("MAP_SHARED_DATA_HOST_DIR",None);env.pop("MAP_PBF_STORE_ID",None)

        # The manual no-host-Python selection uses exactly the same Compose
        # token and two env files; no user configuration is edited by this test.
        from base64 import urlsafe_b64encode
        token=urlsafe_b64encode("store:data/регионы/карта & sample.osm.pbf".encode()).decode().rstrip("=")
        with TemporaryDirectory() as d:
            local=Path(d)/".env.local"
            local.write_text(f"MAP_PBF_STORE_ID={token}\nMAP_SHARED_DATA_HOST_DIR=./custom/shared-store-data\n",encoding="utf-8")
            flags=("--env-file",str(root_dir/".env"),"--env-file",str(local))
            for profile,renderer in ((None,"renderer"),("gpu-cuda","renderer-cuda"),("gpu-nvidia","renderer-nvidia"),("cpu","renderer-cpu")):
                args=flags+(("--profile",profile) if profile else ())
                resolved=config(file,*args)["services"]
                assert environment(resolved["importer"])["MAP_PBF_STORE_ID"]==token
                assert resolved[renderer]["depends_on"]["importer"]["condition"]=="service_completed_successfully"
                a=next(v for v in resolved["importer"]["volumes"] if v["target"]=="/shared-store/data")
                b=next(v for v in resolved[renderer]["volumes"] if v["target"]=="/app/store/data")
                assert a["source"]==b["source"] and Path(a["source"])==root_dir/"custom/shared-store-data" and a["read_only"]
                assert next(v["source"] for v in resolved["importer"]["volumes"] if v["target"]=="/generations")==startup_mounts["/generations"]["source"]
            assert local.read_text(encoding="utf-8").splitlines()[0]=="MAP_PBF_STORE_ID="+token

        assert "/data/source.osm.pbf" not in startup_mounts
        assert Path(startup_mounts["/data"]["source"])==root_dir/"store/vector"
        assert not startup_mounts["/data"].get("read_only",False)
        assert startup_mounts["/generations"]["source"]==next(v["source"] for v in default["renderer"]["volumes"] if v["target"]=="/generations")
        assert all_services["file-importer"]["profiles"]==["files"]
        assert active_service_names(file,"--profile","files")==expected|{"file-importer"}
        old_dir=env.get("MAP_PBF_DIRECTORY");old_file=env.get("MAP_PBF_FILE")
        try:
            env["MAP_PBF_DIRECTORY"]="C:/GIS with spaces"
            env["MAP_PBF_FILE"]="regional sample.osm.pbf"
            custom=config(file)["services"]["importer"]
            assert environment(custom)["MAP_PBF_FILE"]=="regional sample.osm.pbf"
            assert next(v["source"] for v in custom["volumes"] if v["target"]=="/data").replace("\\","/").endswith("GIS with spaces")
        finally:
            for k,v in (("MAP_PBF_DIRECTORY",old_dir),("MAP_PBF_FILE",old_file)):
                if v is None:env.pop(k,None)
                else:env[k]=v
        assert set(imported)=={"db","importer"} and active_service_names(import_file)=={"db","importer"}
        assert imported["db"]==default["db"]
        assert str(default["db"]["shm_size"]) in ("201326592", "192m", "192M")
        assert default["db"]["entrypoint"]==["/bin/sh","/app/resource-profile.sh"]
        assert default["db"]["command"]==["postgres"]
        db_env=environment(default["db"])
        for key,value in {
            "REGION_PG_SHARED_BUFFERS":"192MB","REGION_PG_EFFECTIVE_CACHE_SIZE":"2GB",
            "REGION_PG_WORK_MEM":"6MB","REGION_PG_MAINTENANCE_WORK_MEM":"96MB",
            "REGION_PG_RANDOM_PAGE_COST":"2.5","REGION_PG_EFFECTIVE_IO_CONCURRENCY":"8",
            "REGION_PG_PROFILE":"auto","REGION_PG_STORAGE":"auto",
            "REGION_PG_AUTOVACUUM_WORK_MEM":"auto"}.items():
            assert db_env[key]==value,(key,db_env[key])
        # The shipped profile detects storage; portable deployments can
        # explicitly select generic storage, with identical DB config in both files.
        prior_storage=env.get("REGION_PG_STORAGE")
        env["REGION_PG_STORAGE"]="generic"
        try:
            portable_import=config(import_file)["services"]["db"]
            portable_serve=config(file)["services"]["db"]
            assert portable_import==portable_serve
            assert environment(portable_serve)["REGION_PG_STORAGE"]=="generic"
        finally:
            if prior_storage is None:env.pop("REGION_PG_STORAGE")
            else:env["REGION_PG_STORAGE"]=prior_storage
        profile_mount=[v for v in default["db"]["volumes"] if v["target"]=="/app/resource-profile.sh"]
        assert len(profile_mount)==1 and profile_mount[0]["read_only"]
        assert Path(profile_mount[0]["source"])==root_dir/"import/resource-profile.sh"
        assert import_config["name"]==serving["name"]=="map-regional"
        assert import_config["networks"]==serving["networks"]
        assert import_config["volumes"]==serving["volumes"]
        assert set(rock for rock in imported["importer"]["depends_on"])=={"db"}
        mounts={v["target"]:v for v in imported["importer"]["volumes"]}
        assert mounts["/generations"]["type"]=="bind" and not mounts["/generations"].get("read_only")
        assert Path(mounts["/generations"]["source"])==root_dir/"store/generations"
        assert set(config(file).get("volumes",{}))=={"regional_database"}
        assert not default["db"].get("ports")
        assert mounts["/data/source.osm.pbf"]["read_only"]
        assert not mounts["/data/source.osm.pbf"]["bind"].get("create_host_path",False)
        assert mounts["/data/source.osm.pbf"]["source"].replace("\\","/").endswith("GIS with spaces/region.osm.pbf")
        assert environment(imported["importer"])["IMPORT_MODE"]=="auto"
        # Explicit operator modes remain effective, independent of the safer
        # default. Restore the environment even if the CLI check fails.
        try:
            for mode in ("append","replace"):
                env["IMPORT_MODE"]=mode
                assert environment(config(import_file)["services"]["importer"])["IMPORT_MODE"]==mode
        finally:env.pop("IMPORT_MODE",None)
        assert environment(imported["importer"])["OSM_MAX_PBF_GIB"]=="2"
        assert environment(imported["importer"])["OSM_JOB_TIMEOUT_SECS"]=="10800"
        assert environment(imported["importer"])["OSM_NODE_STORE"]=="auto"
        assert environment(default["renderer"])["MAP_AI_ENABLE"]=="0"
        assert environment(default["renderer"])["MAP_CPU_THREADS"]=="3"
    print(("Regional unified bootstrap/server" if example else "Root")+": profile and cache/role/opt-in checks PASS")

assert sorted(p.relative_to(root).as_posix() for p in root.glob("compose*.yml"))==["compose.yml"]
assert sorted(p.relative_to(root).as_posix() for p in (root/"examples").glob("compose*.yml"))==["examples/compose.yml"]
assert (root/"examples/import/compose.yml").is_file()
validate(root,False)
validate(root/"examples",True)

# Compact env is not a reduction in effective regional performance settings.
# Resolve actual Compose defaults with no inherited tuning or secret env vars.
clean_env={k:v for k,v in os.environ.items() if not k.startswith(("MAP_","REGION_","OSM_","DEM_","COMPOSE_","POSTGRES_","IMPORT_","RENDER_GROUP_ID","VIDEO_GROUP_ID"))}
def clean_config(file,*args,override=None):
    clean=dict(clean_env,**(override or {}))
    return json.loads(subprocess.check_output([*compose_prefix(file),*args,"config","--format","json"],cwd=project_dir(file),env=clean,text=True))

root_defaults=clean_config(root/"compose.yml","--env-file",str(root/".env.example"),"--profile","*")
example=root/"examples"
regional=clean_config(example/"compose.yml","--env-file",str(example/".env"),"--profile","*")
regional_import=clean_config(example/"import/compose.yml","--env-file",str(example/".env"))
assert regional_import["services"]["db"]==regional["services"]["db"]
assert regional_import["name"]==regional["name"]=="map-regional" and regional_import["volumes"]==regional["volumes"] and regional_import["networks"]==regional["networks"]
regional_expected={"MAP_LOG_LEVEL":"debug","MAP_LOG_FORMAT":"json","MAP_SOURCE_REVISION":"","MAP_TEGOLA_ACTIVATION":"1","MAP_TEGOLA_EXAMPLE_BOOTSTRAP":"1","MAP_TEGOLA_EXACT_POINT_PREVIEW":"1","MAP_MVT_ENABLE":"1","MAP_TEGOLA_HELPER_WORKERS":"4","MAP_TEGOLA_MAX_WORKERS":"4",
    "MAP_DISK_TILE_CACHE_MODE":"read-write","MAP_DISK_TILE_CACHE_DIR":"/app/store/cache/tile-png-v1","MAP_DISK_TILE_CACHE_MAX_MIB":"unlimited","MAP_DISK_TILE_CACHE_RESERVE_MIB":"5120","MAP_DISK_TILE_CACHE_TTL_SECS":"86400",
    "MAP_RASTER_SOURCE_CACHE_DIR":"/app/store/cache/raster-source-v1","MAP_RASTER_SOURCE_CACHE_MAX_MIB":"2048",
    "MAP_CPU_THREADS":"auto","MAP_WMS_TILE_WORKERS":"auto","MAP_RENDER_MAX_ACTIVE":"2","MAP_POSTGIS_POOL_IDLE_PER_DSN":"2","MAP_RENDER_SOURCE_FANOUT":"auto","MAP_NOMINATIM_ENDPOINT":"","MAP_NOMINATIM_PUBLIC":"0","MAP_PHOTON_PUBLIC":"1","MAP_PHOTON_ENDPOINT":"","MAP_AI_ENABLE":"0"}
for service,spec in regional["services"].items():
    if service.startswith("renderer"):
        for key,value in regional_expected.items():
            assert environment(spec).get(key)==value,(service,key)
root_expected={"MAP_LOG_LEVEL":"debug","MAP_LOG_FORMAT":"json","MAP_SOURCE_REVISION":"","MAP_TEGOLA_ACTIVATION":"0","MAP_TEGOLA_HELPER_WORKERS":"4","MAP_TEGOLA_MAX_WORKERS":"4",
    "MAP_DISK_TILE_CACHE_MODE":"off","MAP_RASTER_SOURCE_CACHE_DIR":"","MAP_CPU_THREADS":"auto","MAP_WMS_TILE_WORKERS":"auto","MAP_RENDER_MAX_ACTIVE":"2","MAP_POSTGIS_POOL_IDLE_PER_DSN":"2","MAP_NOMINATIM_ENDPOINT":"","MAP_NOMINATIM_PUBLIC":"0","MAP_PHOTON_PUBLIC":"0","MAP_PHOTON_ENDPOINT":""}
for service,spec in root_defaults["services"].items():
    for key,value in root_expected.items():
        assert environment(spec).get(key)==value,(service,key)
# Legacy invocation without an explicit old source must select the canonical
# bootstrap and mount the input directory instead of requiring a stale file.
compat=regional_import["services"]["importer"]
assert compat["entrypoint"]==["/usr/bin/python3","/app/compose_bootstrap.py"]
compat_mounts={v["target"]:v for v in compat["volumes"]}
assert compat_mounts["/data/source.osm.pbf"]["source"].replace("\\","/").endswith("/store/vector")
assert compat_mounts["/data/source.osm.pbf"]["read_only"]
assert compat_mounts["/data-input"]["source"].replace("\\","/").endswith("/store/vector")
assert environment(compat)["RMS_COMPAT_IMPORTER"]=="1"
importer=environment(regional_import["services"]["importer"])
assert importer["IMPORT_MODE"]=="auto" and importer["OSM_CACHE_MB"]=="auto" and importer["OSM_THREADS"]=="auto" and importer["DEM_ACCEPT_COPERNICUS_LICENSE"]=="0"
assert environment(regional["services"]["db"])["REGION_PG_PROFILE"]=="auto"
assert environment(regional["services"]["db"])["REGION_PG_STORAGE"]=="auto"
assert environment(regional["services"]["db"])["REGION_PG_MAX_CONNECTIONS"]=="auto"
# Explicit local overrides and intentionally blank raster cache are preserved.
# Temporary fake secrets only; never inspect a user's actual .env.local.
with TemporaryDirectory() as td:
    local=Path(td)/"overrides.env"
    local.write_text("OSM_PBF=./store/vector/custom.osm.pbf\nPOSTGRES_PASSWORD=fixture-demo-admin\nMAP_READER_PASSWORD=fixture-demo-reader\nMAP_EXAMPLE_PORT=18082\nIMPORT_MODE=replace\nDEM_MODE=off\nMAP_LOG_LEVEL=warn\nMAP_LOG_FORMAT=text\nMAP_TEGOLA_ACTIVATION=1\nMAP_RASTER_SOURCE_CACHE_DIR=\nMAP_SOURCE_REVISION=fixture-source\nMAP_NOMINATIM_ENDPOINT=http://host.docker.internal:8081/search\nMAP_NOMINATIM_PUBLIC=1\nREGION_PG_STORAGE=generic\nREGION_PG_MAX_CONNECTIONS=800\nMAP_TEGOLA_HELPER_WORKERS=2\nMAP_TEGOLA_MAX_WORKERS=3\nMAP_RENDER_MAX_ACTIVE=auto\nMAP_POSTGIS_POOL_IDLE_PER_DSN=auto\n",encoding="utf-8")
    args=("--env-file",str(example/".env"),"--env-file",str(local))
    serve=clean_config(example/"compose.yml",*args,"--profile","*")
    imp=clean_config(example/"import/compose.yml",*args)
    assert serve["services"]["db"]==imp["services"]["db"]
    assert environment(serve["services"]["db"])["REGION_PG_STORAGE"]=="generic"
    assert environment(serve["services"]["db"])["REGION_PG_MAX_CONNECTIONS"]=="800"
    assert environment(imp["services"]["importer"])["IMPORT_MODE"]=="replace"
    assert environment(imp["services"]["importer"])["DEM_MODE"]=="off"
    assert environment(imp["services"]["importer"])["PGPASSWORD"]=="fixture-demo-admin"
    assert environment(imp["services"]["importer"])["MAP_READER_PASSWORD"]=="fixture-demo-reader"
    assert any(v["target"]=="/data/source.osm.pbf" and v["source"].replace("\\","/").endswith("/store/vector/custom.osm.pbf") for v in imp["services"]["importer"]["volumes"])
    for service,spec in serve["services"].items():
        if not service.startswith("renderer"):continue
        actual=environment(spec);assert actual["MAP_LOG_LEVEL"]=="warn" and actual["MAP_LOG_FORMAT"]=="text" and actual["MAP_TEGOLA_ACTIVATION"]=="1"
        assert actual["MAP_RASTER_SOURCE_CACHE_DIR"]=="" and actual["MAP_SOURCE_REVISION"]=="fixture-source"
        assert actual["MAP_TEGOLA_HELPER_WORKERS"]=="2" and actual["MAP_TEGOLA_MAX_WORKERS"]=="3"
        assert actual["MAP_RENDER_MAX_ACTIVE"]=="auto" and actual["MAP_POSTGIS_POOL_IDLE_PER_DSN"]=="auto"
        assert actual["MAP_NOMINATIM_ENDPOINT"]=="http://host.docker.internal:8081/search" and actual["MAP_NOMINATIM_PUBLIC"]=="1" and "password=fixture-demo-reader" in actual["MAP_REGION_DSN"]
        assert str(spec["ports"][0]["published"])=="18082"
    shell=clean_config(example/"compose.yml",*args,override={"MAP_LOG_LEVEL":"error"})
    assert environment(shell["services"]["renderer"])["MAP_LOG_LEVEL"]=="error"
print("Compact env: exact tuned defaults, automatic choices, split lifecycle parity, local overrides and explicit empty raster cache PASS")
