#!/usr/bin/env python3
"""Prepare pinned fixture and start local RustMap (never touches a user project)."""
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
p.add_argument('--backend',choices=['auto','cpu','wgpu'],default='auto')
p.add_argument('--cache',choices=['off','write','read-write'],default='read-write')
p.add_argument('--accept-dem-license',action='store_true')
p.add_argument('--pbf',type=Path)
p.add_argument('--dem',type=Path)
a=p.parse_args()
if not a.accept_dem_license: p.error('Read the README and DEM license; explicit --accept-dem-license is required.')
if not 1024<=a.port<=65535:p.error('port must be 1024..65535')
binary=shutil.which(a.binary)
if not binary:p.error('Integrated RustMap executable unavailable: build it with cargo build --release, or use Compose')
with socket.socket() as sock:
    try:sock.bind(('127.0.0.1',a.port))
    except OSError:p.error(f'Port {a.port} is occupied. Choose another --port; no existing server stopped.')
work=a.work.resolve();args=[sys.executable,str(here/'prepare.py'),'--work',str(work),'--accept-dem-license']
for name,path in [('pbf',a.pbf),('dem',a.dem)]:
    if path:args.extend(['--'+name,str(path)])
subprocess.run(args,check=True)
# Explicitly pass only executable environment plus known renderer values; don't
# inherit MAP_* project, DB, cache, source or credential overrides.
env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
env.update(MAP_CONFIG=str(work/'config.json'),MAP_DEM_CONFIG=str(work/'dem-registry.json'),MAP_BIND=f'127.0.0.1:{a.port}',MAP_RENDERER='cpu',MAP_OBLIQUE_BACKEND=a.backend,MAP_DISK_TILE_CACHE_MODE=a.cache,MAP_DISK_TILE_CACHE_EPOCH='monaco-scene3d-v1',MAP_DISK_TILE_CACHE_DIR=str(work/'cache'),MAP_DISK_TILE_CACHE_MAX_MIB='1024',MAP_DISK_TILE_CACHE_TTL_SECS='86400')
web=here.parent.parent/'web'/'dist'
if web.is_dir():env['MAP_WEB_DIST']=str(web)
print(f'RustMap synthetic Monaco scene: http://127.0.0.1:{a.port}',flush=True)
try:subprocess.run([str(Path(binary).resolve())],cwd=work,env=env,check=True)
except KeyboardInterrupt:pass
