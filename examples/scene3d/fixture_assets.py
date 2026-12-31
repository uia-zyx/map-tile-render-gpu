"""Verify shipped engine asset registries without redownloading or duplicating their files."""
from pathlib import Path
import json
from regional_sources import sha


def _read(root, name):
    p=root/name
    if not p.is_file() or p.is_symlink() or p.stat().st_size>4*1024**2:raise ValueError(f'Asset registry missing/invalid: {p}')
    return json.loads(p.read_text(encoding='utf-8')),sha(p)


def _asset(root, name, expected, size=None):
    if not isinstance(name,str) or Path(name).name!=name or name.startswith('.') or '..' in name:
        raise ValueError('Asset registry must use safe basenames')
    p=root/name
    if not p.is_file() or p.is_symlink() or p.stat().st_size>32*1024**2 or (size is not None and p.stat().st_size!=size) or sha(p)!=expected:
        raise ValueError(f'Shipped engine asset missing or checksum mismatch: {name}')
    return p.stat().st_size


def verify_assets(material_root,mesh_root):
    """Only audit repository assets. An arbitrary prebuilt binary may differ;
    native renderer capabilities, not this manifest, attest its backend."""
    materials,mhash=_read(material_root,'manifest.json');meshes,shash=_read(mesh_root,'provenance.json')
    texture_sets=[];models=[];total=0
    for source in materials.get('textures',[]):
        maps=source.get('maps',{})
        if source.get('license')!='CC0-1.0' or not maps:raise ValueError('Expected licensed texture set with map records')
        names=[]
        for channel,m in maps.items():
            # Canonical registry records derivative bytes and source credit.
            if 'derivative' not in m:continue
            total+=_asset(material_root,m['derivative'],m['derivative_sha256'],m.get('derivative_bytes'));names.append(channel)
        if not names:raise ValueError('No verified runtime maps in material registry')
        texture_sets.append({'asset':source['asset'],'role':source['role'],'license':source['license'],'source':source['source_page'],'channels':names})
    for a in meshes.get('assets',[]):
        if a.get('license')!='CC0-1.0':raise ValueError('Expected licensed built-in model')
        total+=_asset(mesh_root,a['id']+'.json',a['generated_sha256'])
        models.append({'asset':a['id'],'license':a['license'],'creator':a['creator'],'source':a['official_page']})
    if not texture_sets or not models:raise ValueError('Complete built-in material and model registries are required')
    result={'verification':'repository assets SHA256 verified; native capability is separately reported','material_registry_sha256':mhash,'mesh_registry_sha256':shash,'texture_sets':texture_sets,'models':models,'verified_runtime_bytes':total,'no_runtime_download':True}
    # V12 real alpha-cutout foliage keeps its own canonical CC0 provenance.
    provenance=mesh_root/'leaf_cutout_provenance.json';atlas=mesh_root/'leaf_cutout.png'
    if provenance.exists() or atlas.exists():
        leaf,leaf_hash=_read(mesh_root,provenance.name)
        if leaf.get('license') not in ('CC0-1.0','CC0','CC0 1.0'):raise ValueError('Expected licensed foliage atlas')
        result['foliage_atlas']={'asset':leaf['asset'],'license':leaf['license'],'source':leaf['asset_url'],'registry_sha256':leaf_hash,'atlas_sha256':leaf['sha256'],'alpha_coverage_fraction':leaf.get('alpha_coverage_fraction')}
        result['verified_runtime_bytes']+=_asset(mesh_root,atlas.name,leaf['sha256'])
    return result


def engine_assets(script):
    # Local source checkout or explicit read-only Compose mounts. Never search
    # arbitrary files or copy texture packs into the output area.
    repo=script.parents[1]/'src'/'engine'
    material_root=repo/'material_assets';mesh_root=repo/'scene_assets'
    if not material_root.is_dir():material_root=Path('/registry/materials')
    if not mesh_root.is_dir():mesh_root=Path('/registry/meshes')
    return verify_assets(material_root,mesh_root)
