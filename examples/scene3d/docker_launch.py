"""One-command Compose orchestration. Uses only Python's standard library."""
from pathlib import Path
import os
import re
import subprocess


def docker_plan(a,here):
    if not re.fullmatch(r'[a-z0-9][a-z0-9_-]{0,62}',a.compose_project):raise ValueError('Compose project name must use lowercase letters, digits, _ or -')
    command=['docker','compose','-p',a.compose_project,'-f',str(here/'compose.yml')]
    if a.backend=='cpu':command+=['-f',str(here/'compose.cpu.yml')]
    elif a.backend=='gpu':
        if a.gpu_vendor not in ('any','nvidia'):raise ValueError('This Compose strict GPU override supports NVIDIA only; AMD/Intel use native launcher or host-specific device configuration')
        command+=['-f',str(here/'compose.nvidia.yml')]
    elif a.nvidia_auto:
        if a.backend!='auto':raise ValueError('--nvidia-auto is only valid with --backend auto')
        command+=['-f',str(here/'compose.nvidia-auto.yml')]
    env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_SCENE_PORT=str(a.port),MAP_DISK_TILE_CACHE_MODE=a.cache,MAP_OBLIQUE_BACKEND='wgpu' if a.backend=='gpu' else a.backend)
    prepare=['--accept-dem-license'];mounts=[]
    # Bind only the explicitly selected local inputs, read-only. The Compose
    # command receives a list, never a shell command string or credentials.
    for key,path,suffix in [('pbf',a.pbf,'region.osm.pbf'),('dem',a.dem,'dem.tif'),('dem-dir',a.dem_dir,'dem-directory'),('imagery',a.imagery,'imagery.tif')]:
        if path:
            path=path.resolve()
            if key=='dem-dir' and not path.is_dir() or key!='dem-dir' and not path.is_file():raise ValueError(f'Invalid local input: {key}')
            target=f'/operator-input/{suffix}'
            name=str(path)
            if any(c in name for c in ('\n','\r','\x00')):raise ValueError('Invalid input mount path')
            mounts.extend(['--volume',f'{name}:{target}:ro']);prepare.extend(['--'+key,target])
    for key,value in [('pbf-url',a.pbf_url),('pbf-sha256',a.pbf_sha256),('imagery-attribution',a.imagery_attribution),('imagery-kind',a.imagery_kind)]:
        if value:prepare.extend(['--'+key,value])
    for key,values in [('bbox',a.bbox),('sea-seed',a.sea_seed)]:
        if values:prepare.extend(['--'+key,*map(str,values)])
    prepare+=['--vehicles-per-km',str(a.vehicles_per_km),'--vehicle-seed',str(a.vehicle_seed)]
    steps=[command+['config','--quiet']]
    if not a.skip_build:steps.append(command+['build','renderer'])
    steps+= [command+['run','--rm','--no-deps',*mounts,'prepare',*prepare],command+['up','-d','--no-build','renderer']]
    gallery=None
    if a.gallery:
        gallery=command+['run','--rm','--no-deps','gallery','--span',str(a.gallery_span),'--imagery-layer','auto','--project-style',a.project_style]
        if a.gallery_zoom:gallery+=['--zoom',str(a.gallery_zoom)]
        if a.gallery_lon is not None:gallery+=['--lon',str(a.gallery_lon),'--lat',str(a.gallery_lat)]
        if a.gallery_variants:gallery+=['--variants',a.gallery_variants]
        if a.gallery_allow_partial_imagery:gallery+=['--allow-partial-imagery']
        if a.gallery_include_raytrace:gallery+=['--include-raytrace']
    return command,steps,env,gallery


def execute(a,here,wait_ready):
    command,steps,env,gallery=docker_plan(a,here)
    for step in steps:subprocess.run(step,cwd=here,env=env,check=True)
    try:wait_ready(f'http://127.0.0.1:{a.port}',a.backend=='gpu','nvidia')
    except (OSError,ValueError,RuntimeError) as e:
        raise SystemExit(f'Scene renderer started but native 3D readiness failed: {e}. Inspect its logs; no unverified fallback was reported.')
    subprocess.run(command+['run','--rm','--no-deps','provision'],cwd=here,env=env,check=True)
    print(f'Ready RustMap project: http://127.0.0.1:{a.port}/?project={a.project_style}',flush=True)
    if gallery:subprocess.run(gallery,cwd=here,env=env,check=True)
    print(f'Compose project {a.compose_project}: use docker compose -p {a.compose_project} down to stop services without deleting source data.',flush=True)
