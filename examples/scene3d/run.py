#!/usr/bin/env python3
"""Prepare regional fixture and start local RustMap (never touches a user project)."""
import argparse
import os
import shutil
import socket
import subprocess
import sys
from pathlib import Path

here=Path(__file__).resolve().parent
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--binary',default='map-tile-render-gpu',help='Path to integrated RustMap executable or PATH name')
p.add_argument('--work',type=Path,default=here/'work')
p.add_argument('--port',type=int,default=8087)
p.add_argument('--backend',choices=['auto','cpu','wgpu','gpu'],default='auto')
p.add_argument('--gpu-vendor',choices=['any','nvidia','amd','intel'],default='any',help='Strict gpu backend vendor')
p.add_argument('--cache',choices=['off','write','read-write'],default='read-write')
p.add_argument('--accept-dem-license',action='store_true')
source=p.add_mutually_exclusive_group()
source.add_argument('--pbf',type=Path);source.add_argument('--pbf-url')
p.add_argument('--pbf-sha256');p.add_argument('--bbox',nargs=4,type=float)
dem=p.add_mutually_exclusive_group();dem.add_argument('--dem',type=Path);dem.add_argument('--dem-dir',type=Path)
p.add_argument('--sea-seed',nargs=2,type=float)
p.add_argument('--vehicles-per-km',type=float,default=5)
p.add_argument('--vehicle-seed',type=int,default=1)
p.add_argument('--imagery',type=Path);p.add_argument('--imagery-attribution')
a=p.parse_args()
if not a.accept_dem_license: p.error('Read the README and DEM license; explicit --accept-dem-license is required.')
if not 1024<=a.port<=65535:p.error('port must be 1024..65535')
binary=shutil.which(a.binary)
if not binary:p.error('Integrated RustMap executable unavailable: build it with cargo build --release, or use Compose')
with socket.socket() as sock:
    try:sock.bind(('127.0.0.1',a.port))
    except OSError:p.error(f'Port {a.port} is occupied. Choose another --port; no existing server stopped.')
work=a.work.resolve();args=[sys.executable,str(here/'prepare.py'),'--work',str(work),'--accept-dem-license']
for name,path in [('pbf',a.pbf),('pbf-url',a.pbf_url),('pbf-sha256',a.pbf_sha256),('dem',a.dem),('dem-dir',a.dem_dir)]:
    if path:args.extend(['--'+name,str(path)])
for name,values in [('bbox',a.bbox),('sea-seed',a.sea_seed)]:
    if values:args.extend(['--'+name,*map(str,values)])
args.extend(['--vehicles-per-km',str(a.vehicles_per_km),'--vehicle-seed',str(a.vehicle_seed)])
if a.imagery:args.extend(['--imagery',str(a.imagery),'--imagery-attribution',a.imagery_attribution or ''])
subprocess.run(args,check=True)
(work/'gallery').mkdir(exist_ok=True)
# Explicitly pass only executable environment plus known renderer values; don't
# inherit MAP_* project, DB, cache, source or credential overrides.
env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
env.update(MAP_CONFIG=str(work/'config.json'),MAP_DEM_CONFIG=str(work/'dem-registry.json'),MAP_BIND=f'127.0.0.1:{a.port}',MAP_RENDERER='cpu',MAP_OBLIQUE_BACKEND='wgpu' if a.backend=='gpu' else a.backend,MAP_DISK_TILE_CACHE_MODE=a.cache,MAP_DISK_TILE_CACHE_EPOCH='regional-scene3d-v2',MAP_SCENE_GALLERY_DIR=str(work/'gallery'),MAP_DISK_TILE_CACHE_DIR=str(work/'cache'),MAP_DISK_TILE_CACHE_MAX_MIB='1024',MAP_DISK_TILE_CACHE_TTL_SECS='86400')
if a.backend=='gpu':env.update(MAP_RENDERER='gpu',MAP_GPU_BACKEND='vulkan',MAP_GPU_VENDOR=a.gpu_vendor,MAP_REQUIRE_HARDWARE_GPU='1')
web=here.parent.parent/'web'/'dist'
if web.is_dir():env['MAP_WEB_DIST']=str(web)
print(f'RustMap regional synthetic scene: http://127.0.0.1:{a.port}',flush=True)
if a.backend!='gpu':
    try:subprocess.run([str(Path(binary).resolve())],cwd=work,env=env,check=True)
    except KeyboardInterrupt:pass
else:
    import time
    from check_hardware import run as verify_gpu
    server=subprocess.Popen([str(Path(binary).resolve())],cwd=work,env=env)
    try:
        deadline=time.monotonic()+120; last=None
        while server.poll() is None and time.monotonic()<deadline:
            try:
                print('Confirmed 3D Vulkan:',verify_gpu(f'http://127.0.0.1:{a.port}',a.gpu_vendor),flush=True);break
            except (OSError,ValueError) as exc:last=exc;time.sleep(1)
        else:raise SystemExit(f'Strict hardware 3D capability check failed: {last}; no CPU/software fallback.')
        server.wait()
    except KeyboardInterrupt:pass
    finally:
        if server.poll() is None:
            server.terminate()
            try:server.wait(timeout=10)
            except subprocess.TimeoutExpired:server.kill();server.wait()
