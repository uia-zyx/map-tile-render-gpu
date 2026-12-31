"""Canonical camera presets shared by editor, gallery and the ready project."""
from pathlib import Path
import json
import re
from regional_sources import atomic_json

HERE=Path(__file__).resolve().parent
# Allowlisted current native camera keys. No arbitrary request/url or file fields.
PARAMS={'renderer','ray_relief','tilt','azimuth','lighting','fallback_height','sensor','gsd_cm','blur','haze','noise','noise_kind','motion','motion_angle','quality','light_quality','ambient','ao','shadow','shadow_softness','imagery','imagery_opacity','imagery_blend','imagery_roofs','weather','weather_intensity','weather_seed','season','contrast','exposure','saturation'}


def profiles():
    value=json.loads((HERE/'scene_styles.json').read_text(encoding='utf-8'));rows=value.get('profiles',[])
    if value.get('version')!=1 or not 1<=len(rows)<=16:raise ValueError('Invalid scene material style catalog')
    ids=set()
    for row in rows:
        id=row.get('id','')
        if id in ids or not re.fullmatch(r'scene-[a-z0-9-]{1,60}',id):raise ValueError('Invalid or duplicate project style')
        ids.add(id)
        if not isinstance(row.get('colors'),dict) or any(not re.fullmatch(r'#[0-9a-fA-F]{6}',c) for c in row['colors'].values()):raise ValueError('Invalid material style palette')
    return rows


def catalog(imagery_layer=None):
    value=json.loads((HERE/'scene_presets.json').read_text(encoding='utf-8'));rows=value.get('items',[]);known={x['id'] for x in profiles()}
    if value.get('version')!=1 or not 1<=len(rows)<=96:raise ValueError('Invalid scene preset catalog')
    ids=set();items=[]
    for row in rows:
        i=row.get('id','');params=dict(row['params']);needs=row.get('requires_imagery',False)
        if (i in ids or not re.fullmatch(r'[a-z0-9]+(?:-[a-z0-9]+)*',i) or row.get('mode') not in ('png','live','both')
            or row.get('project_style') not in known or set(params)-PARAMS or not isinstance(row.get('experimental'),bool)
            or not isinstance(needs,bool)):raise ValueError(f'Invalid scene preset {i}')
        if needs!=(params.get('imagery')=='$imagery'):raise ValueError(f'Invalid imagery binding in {i}')
        if params.get('renderer')=='raytrace' and (not row['experimental'] or row['mode']!='png' or params.get('light_quality')!=0):raise ValueError('Raytrace must be explicit, experimental and PNG-only')
        if row['mode']=='live' and any(k in params for k in ('renderer','sensor','gsd_cm','motion','blur','noise')):raise ValueError('Server PNG sensor/ray controls are not Live presets')
        if needs:params['imagery']=imagery_layer or 'none'
        ids.add(i);items.append(dict(row,params=params,available=not needs or bool(imagery_layer)))
    return {'version':1,'synthetic':True,'items':items,'projects':[{'id':r['id'],'title':r['title'],'description':r['description'],'description_ru':r['description_ru']} for r in profiles()]}


def write_catalog(work,manifest):
    image=manifest.get('source',{}).get('imagery') or {};gallery=work/'gallery';gallery.mkdir(exist_ok=True)
    atomic_json(gallery/'presets.json',catalog(image.get('layer_id')))
