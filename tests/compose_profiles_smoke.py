"""Actual Compose configuration validation without a daemon/device.

Usage: python3 tests/compose_profiles_smoke.py docker compose
or point it at a standalone official docker-compose CLI.
"""
import json
import os
from pathlib import Path
import subprocess
import sys

root=Path(__file__).resolve().parents[1]
cli=sys.argv[1:] or ["docker","compose"]
env=dict(os.environ,MAP_RENDER_IMAGE="map-profile-smoke:test",
         MAP_RENDERER="auto",MAP_GPU_BACKEND="vulkan",MAP_GPU_VENDOR="any",
         MAP_REQUIRE_HARDWARE_GPU="0",MAP_GPU_DEVICE="/dev/null:/dev/null",
         MAP_POSTGIS_QUERY_CACHE_TTL_SECS="17", MAP_MVT_ENABLE="1",
         RENDER_GROUP_ID="44",VIDEO_GROUP_ID="44",
         MAP_DRM_DEVICE="/dev/dri/renderD129",MAP_AUTO_DRM_VENDOR="intel",
         DISPLAY=":0",MAP_WSLG_GPU_NAME="NVIDIA")
env.pop("COMPOSE_PROFILES",None)

def config(file,*args):
    return json.loads(subprocess.check_output([*cli,"-f",str(file),*args,
                                              "config","--format","json"],
                                             cwd=file.parent,env=env,text=True))
def active_service_names(file,*args):
    return set(subprocess.check_output([*cli,"-f",str(file),*args,
                                        "config","--services"],
                                       cwd=file.parent,env=env,text=True).splitlines())
def environment(service):
    raw=service["environment"]
    return dict(v.split("=",1) for v in raw) if isinstance(raw,list) else raw
def validate(root_dir,example):
    file=root_dir/"compose.yml"
    default=config(file)["services"]
    expected={"renderer","db","importer"} if example else {"renderer"}
    assert active_service_names(file)==expected
    assert environment(default["renderer"])["MAP_RENDERER"]=="auto"
    assert environment(default["renderer"])["MAP_POSTGIS_QUERY_CACHE_TTL_SECS"]=="17"
    assert environment(default["renderer"])["MAP_MVT_ENABLE"]=="1"
    all_services=config(file,"--profile","*")["services"]
    profiles={"renderer-cpu":"cpu","renderer-nvidia":"gpu-nvidia",
              "renderer-drm":"gpu-drm","renderer-wslg":"gpu-wslg"}
    assert set(all_services)==expected|profiles.keys()
    for service,profile in profiles.items():
        renderer=all_services[service]
        assert renderer["profiles"]==[profile]
        assert renderer["image"]==default["renderer"]["image"]=="map-profile-smoke:test"
        assert renderer["ports"]==default["renderer"]["ports"]
        assert renderer.get("pull_policy")=="never"
        assert environment(renderer)["MAP_POSTGIS_QUERY_CACHE_TTL_SECS"]=="17"
        assert environment(renderer)["MAP_MVT_ENABLE"]=="1"
        assert not renderer.get("privileged",False)
        if example:
            assert renderer["depends_on"]["importer"]["condition"]=="service_completed_successfully"
        assert any(v["target"]=="/app/projects" for v in renderer["volumes"])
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
    drm=all_services["renderer-drm"]
    assert environment(drm)["MAP_GPU_VENDOR"]=="intel"
    assert environment(drm)["MAP_GPU_BACKEND"]=="vulkan"
    assert drm["devices"]==["/dev/dri/renderD129:/dev/dri/renderD129"]
    assert drm["group_add"]==["44"]
    wsl=all_services["renderer-wslg"]
    assert environment(wsl)["MAP_GPU_VENDOR"]=="nvidia" and environment(wsl)["MAP_GPU_BACKEND"]=="gl"
    assert wsl["devices"]==["/dev/dxg:/dev/dxg"]
    mounts={v["target"]:v for v in wsl["volumes"]}
    for m in ("/usr/lib/wsl","/tmp/.X11-unix"):
        assert mounts[m]["read_only"] and not mounts[m]["bind"]["create_host_path"]
    # Backward compatibility: old documented override pairs still target
    # only the original renderer and keep other new profiles inactive.
    for profile in ("nvidia","amd-intel","wslg-gl"):
        legacy=config(file,"-f",str(root_dir/f"compose.gpu.{profile}.yml"))["services"]
        assert active_service_names(file,"-f",str(root_dir/f"compose.gpu.{profile}.yml"))==expected
        assert environment(legacy["renderer"])["MAP_REQUIRE_HARDWARE_GPU"]=="1"
        assert environment(legacy["renderer"])["MAP_POSTGIS_QUERY_CACHE_TTL_SECS"]=="17"
        assert environment(legacy["renderer"])["MAP_MVT_ENABLE"]=="1"
        groups=legacy["renderer"].get("group_add",[])
        assert len(groups)==len(set(groups))
    print(("Monaco" if example else "Root")+": one Compose, default services, four profiles, cache TTL/MVT opt-in inheritance and three GPU overrides PASS")

validate(root,False)
validate(root/"examples/osm-postgis",True)
