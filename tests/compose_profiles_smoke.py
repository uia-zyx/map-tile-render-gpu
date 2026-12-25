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
    assert environment(default["renderer"])["MAP_POSTGIS_QUERY_CACHE_TTL_SECS"]=="17"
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
    assert set(all_services)==expected|profiles.keys()|({"renderer-cuda"} if not example else set())
    if not example:
        cuda=all_services['renderer-cuda']
        assert cuda['profiles']==['gpu-cuda'] and cuda['build']['target']=='cuda'
        assert cuda['image']!=default['renderer']['image'] and cuda['ports']==default['renderer']['ports']
        assert environment(cuda)['MAP_RENDERER']=='cuda' and environment(cuda)['MAP_REQUIRE_HARDWARE_GPU']=='1'
        assert cuda['deploy']['resources']['reservations']['devices'][0]['count'] in ('all',-1)
        assert not cuda.get('devices') and not cuda.get('privileged',False)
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
