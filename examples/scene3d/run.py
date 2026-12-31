#!/usr/bin/env python3
"""Prepare one isolated regional scene, launch native or Compose, optionally render the gallery."""
import argparse
import json
import math
import os
import shutil
import socket
import subprocess
import sys
import time
import urllib.request
from pathlib import Path
from check_hardware import check

HERE=Path(__file__).resolve().parent


def parse_args():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--docker',action='store_true',help='Use local Docker Compose build and isolated volume; no host GDAL/Pillow required')
    p.add_argument('--compose-project',default='rustmap-regional-scene3d')
    p.add_argument('--skip-build',action='store_true',help='Use existing local scene image, never pull a remote image')
    p.add_argument('--nvidia-auto',action='store_true',help='Expose NVIDIA graphics devices in Docker auto mode (native renderer may fall back)')
    p.add_argument('--binary',default='map-tile-render-gpu',help='Local integrated RustMap executable or PATH name')
    p.add_argument('--work',type=Path,default=HERE/'work')
    p.add_argument('--port',type=int,default=8087)
    p.add_argument('--backend',choices=['auto','cpu','wgpu','gpu'],default='auto')
    p.add_argument('--gpu-vendor',choices=['any','nvidia','amd','intel'],default='any',help='Strict gpu backend vendor')
    p.add_argument('--cache',choices=['off','write','read-write'],default='read-write')
    p.add_argument('--accept-dem-license',action='store_true')
    source=p.add_mutually_exclusive_group();source.add_argument('--pbf',type=Path);source.add_argument('--pbf-url')
    p.add_argument('--pbf-sha256');p.add_argument('--bbox',nargs=4,type=float)
    dem=p.add_mutually_exclusive_group();dem.add_argument('--dem',type=Path);dem.add_argument('--dem-dir',type=Path)
    p.add_argument('--sea-seed',nargs=2,type=float);p.add_argument('--vehicles-per-km',type=float,default=5);p.add_argument('--vehicle-seed',type=int,default=1)
    p.add_argument('--imagery',type=Path);p.add_argument('--imagery-attribution');p.add_argument('--imagery-kind',choices=['aerial','satellite','other','unknown'])
    p.add_argument('--project-style',choices=['scene-natural','scene-aerial','scene-cartographic','scene-night','scene-terrain'],default='scene-natural',help='Suggested saved project and optional gallery render style')
    p.add_argument('--gallery-include-raytrace',action='store_true',help='Opt in to slow experimental CPU BVH variants')
    p.add_argument('--gallery',action='store_true',help='After readiness, generate native gallery in the prepared fixture')
    p.add_argument('--gallery-allow-partial-imagery',action='store_true');p.add_argument('--gallery-lon',type=float);p.add_argument('--gallery-lat',type=float);p.add_argument('--gallery-zoom',type=int,choices=range(1,23));p.add_argument('--gallery-span',type=int,choices=[2,4],default=2);p.add_argument('--gallery-variants')
    a=p.parse_args()
    if not a.accept_dem_license:p.error('Read the README and DEM license; explicit --accept-dem-license is required.')
    if not 1024<=a.port<=65535:p.error('port must be 1024..65535')
    if a.imagery and not a.imagery_attribution:p.error('--imagery-attribution is required with --imagery')
    if a.imagery_kind and not a.imagery:p.error('--imagery-kind requires --imagery')
    if a.docker and a.work.resolve()!=(HERE/'work').resolve():p.error('Docker uses an isolated named volume, not --work; use --compose-project to select a separate region')
    if not a.docker and (a.nvidia_auto or a.skip_build):p.error('--nvidia-auto and --skip-build require --docker')
    if a.nvidia_auto and a.backend!='auto':p.error('--nvidia-auto is only valid with --backend auto')
    if (a.gallery_lon is None)!=(a.gallery_lat is None) or a.gallery_lon is not None and not (math.isfinite(a.gallery_lon) and math.isfinite(a.gallery_lat) and -180<=a.gallery_lon<=180 and -85<=a.gallery_lat<=85):p.error('Provide both valid --gallery-lon and --gallery-lat')
    if not a.gallery and (a.gallery_include_raytrace or a.gallery_variants or a.gallery_zoom or a.gallery_lon is not None or a.gallery_allow_partial_imagery):p.error('Gallery settings require --gallery')
    if a.backend=='gpu' and a.gallery_include_raytrace:p.error('Strict GPU mode cannot include CPU ray tracing; choose --backend cpu or auto')
    if a.backend=='gpu' and a.gallery_variants:
        from scene_catalog import catalog
        chosen=set(a.gallery_variants.split(','))
        if any(x['id'] in chosen and x['params'].get('renderer')=='raytrace' for x in catalog()['items']):p.error('Strict GPU mode cannot select experimental CPU ray trace variants')
    with socket.socket() as sock:
        try:sock.bind(('127.0.0.1',a.port))
        except OSError:p.error(f'Port {a.port} is occupied. Stop the previous example or choose another --port; no existing server stopped.')
    return a,p


def wait_ready(base,strict=False,vendor='any',server=None):
    deadline=time.monotonic()+120;last=None
    while time.monotonic()<deadline and (server is None or server.poll() is None):
        try:
            with urllib.request.urlopen(base+'/tiles3d/capabilities',timeout=15) as response:caps=json.load(response)
            if caps.get('enabled') is not True:raise ValueError('native 3D unavailable')
            result=check(caps,vendor) if strict else {'renderer':caps.get('renderer'),'adapter':caps.get('adapter'),'pbr':caps.get('pbr')}
            print('Confirmed 3D:',json.dumps(result,ensure_ascii=False),flush=True);return caps
        except (OSError,ValueError) as exc:last=exc;time.sleep(1)
    raise RuntimeError(f'Native 3D readiness check failed: {last}')


def native(a,p):
    binary=shutil.which(a.binary)
    if not binary:p.error('Integrated RustMap executable unavailable: build it with cargo build --release, or use --docker')
    work=a.work.resolve();args=[sys.executable,str(HERE/'prepare.py'),'--work',str(work),'--accept-dem-license']
    for name,value in [('pbf',a.pbf),('pbf-url',a.pbf_url),('pbf-sha256',a.pbf_sha256),('dem',a.dem),('dem-dir',a.dem_dir),('imagery',a.imagery),('imagery-attribution',a.imagery_attribution),('imagery-kind',a.imagery_kind)]:
        if value:args.extend(['--'+name,str(value)])
    for name,values in [('bbox',a.bbox),('sea-seed',a.sea_seed)]:
        if values:args.extend(['--'+name,*map(str,values)])
    args.extend(['--vehicles-per-km',str(a.vehicles_per_km),'--vehicle-seed',str(a.vehicle_seed)])
    subprocess.run(args,check=True)
    (work/'gallery').mkdir(exist_ok=True)
    (work/'projects').mkdir(exist_ok=True)
    # Do not inherit MAP_* project, DB, cache, source or credential overrides.
    env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_CONFIG=str(work/'config.json'),MAP_PROJECTS_DIR=str(work/'projects'),MAP_DEM_CONFIG=str(work/'dem-registry.json'),MAP_BIND=f'127.0.0.1:{a.port}',MAP_RENDERER='cpu',MAP_OBLIQUE_BACKEND='wgpu' if a.backend=='gpu' else a.backend,MAP_DISK_TILE_CACHE_MODE=a.cache,MAP_DISK_TILE_CACHE_EPOCH='regional-scene3d-v2',MAP_SCENE_GALLERY_DIR=str(work/'gallery'),MAP_DISK_TILE_CACHE_DIR=str(work/'cache'),MAP_DISK_TILE_CACHE_MAX_MIB='1024',MAP_DISK_TILE_CACHE_TTL_SECS='86400')
    if a.backend=='gpu':env.update(MAP_RENDERER='gpu',MAP_GPU_BACKEND='vulkan',MAP_GPU_VENDOR=a.gpu_vendor,MAP_REQUIRE_HARDWARE_GPU='1')
    web=HERE.parents[1]/'web'/'dist'
    if web.is_dir():env['MAP_WEB_DIST']=str(web)
    base=f'http://127.0.0.1:{a.port}';print(f'RustMap regional synthetic scene: {base}',flush=True)
    server=subprocess.Popen([str(Path(binary).resolve())],cwd=work,env=env)
    try:
        wait_ready(base,a.backend=='gpu',a.gpu_vendor,server)
        from project_presets import provision
        result=provision(base,work/'manifest.json')
        print(f'Open ready project: {base}/?project={a.project_style}',flush=True)
        if a.gallery:
            gallery=[sys.executable,str(HERE/'gallery.py'),base,str(work/'gallery'),'--manifest',str(work/'manifest.json'),'--span',str(a.gallery_span),'--imagery-layer','auto','--project-style',a.project_style]
            if a.gallery_zoom:gallery+=['--zoom',str(a.gallery_zoom)]
            if a.gallery_lon is not None:gallery+=['--lon',str(a.gallery_lon),'--lat',str(a.gallery_lat)]
            if a.gallery_variants:gallery+=['--variants',a.gallery_variants]
            if a.gallery_allow_partial_imagery:gallery+=['--allow-partial-imagery']
            if a.gallery_include_raytrace:gallery+=['--include-raytrace']
            subprocess.run(gallery,check=True)
        code=server.wait()
        if code:raise SystemExit(code)
    except KeyboardInterrupt:pass
    finally:
        if server.poll() is None:
            server.terminate()
            try:server.wait(timeout=10)
            except subprocess.TimeoutExpired:server.kill();server.wait()


def main():
    a,p=parse_args()
    if a.docker:
        if not shutil.which('docker'):p.error('Docker Desktop / Docker Compose CLI is unavailable')
        from docker_launch import execute
        try:execute(a,HERE,wait_ready)
        except ValueError as exc:p.error(str(exc))
    else:native(a,p)
if __name__=='__main__':main()
