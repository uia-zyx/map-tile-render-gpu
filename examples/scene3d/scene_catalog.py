"""Canonical camera presets shared by editor, gallery and the ready project."""
from pathlib import Path
import json
import re
from regional_sources import atomic_json

HERE=Path(__file__).resolve().parent
# Allowlisted current native camera keys. No arbitrary request/url or file fields.
PARAMS={'renderer','ray_relief','geometry_relief_cm','cloud_type','tilt','azimuth','lighting','fallback_height','sensor','gsd_cm','blur','haze','noise','noise_kind','motion','motion_angle','quality','light_quality','ambient','ao','shadow','shadow_softness','imagery','imagery_opacity','imagery_blend','imagery_roofs','weather','weather_intensity','weather_seed','season','contrast','exposure','saturation'}


def profiles():
    value=json.loads((HERE/'scene_styles.json').read_text(encoding='utf-8'));rows=value.get('profiles',[])
    if value.get('version')!=1 or value.get('primary_photo_style')!='scene-aerial' or not 1<=len(rows)<=16:raise ValueError('Invalid scene material style catalog')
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
        if row['mode']=='live' and any(k in params for k in ('renderer','sensor','gsd_cm','motion','blur','noise','cloud_type','geometry_relief_cm')):raise ValueError('Server PNG sensor/ray/cloud/relief controls are not Live presets')
        if 'cloud_type' in params and (params['cloud_type'] not in ('auto','cumulus','stratus','cirrus','cumulonimbus') or row['mode']!='png' or params.get('weather') not in ('cloudy','rain','snow')):raise ValueError('Cloud profile requires PNG cloud weather')
        for k in ('recommended_zoom','min_zoom','max_zoom'):
            if k in row and (type(row[k]) is not int or not 1<=row[k]<=22):raise ValueError('Invalid preset zoom')
        if row.get('min_zoom',1)>row.get('max_zoom',22) or 'recommended_zoom' in row and not row.get('min_zoom',1)<=row['recommended_zoom']<=row.get('max_zoom',22):raise ValueError('Inconsistent preset zoom limits')
        if 'geometry_relief_cm' in params and (type(params['geometry_relief_cm']) is not int or not 0<=params['geometry_relief_cm']<=30 or row['mode']!='png' or row.get('min_zoom',1)<19 or not row.get('gallery_opt_in')):raise ValueError('Roof geometry relief is an opt-in PNG-only z19+ comparison')
        if 'gallery_opt_in' in row and type(row['gallery_opt_in']) is not bool:raise ValueError('Invalid gallery opt-in')
        if 'primary_photo' in row and type(row['primary_photo']) is not bool:raise ValueError('Invalid primary photo preset')
        if row.get('requires_geometry_visibility') and (params.get('renderer')!='raytrace' or not row.get('experimental')):raise ValueError('Geometry sunlight visibility proof requires experimental CPU BVH')
        if needs:params['imagery']=imagery_layer or 'none'
        ids.add(i);items.append(dict(row,params=params,available=not needs or bool(imagery_layer)))
    primary=[i for i in items if i.get('primary_photo')]
    if len(primary)!=6 or any(i['requires_imagery'] or i['experimental'] or i['project_style']!='scene-aerial' or not i['available'] for i in primary):raise ValueError('Expected six primary photo presets on one canonical source style')
    return {'version':1,'synthetic':True,'items':items,'primary_items':primary,'projects':[{'id':r['id'],'title':r['title'],'description':r['description'],'description_ru':r['description_ru']} for r in profiles()]}


def write_catalog(work,manifest):
    image=manifest.get('source',{}).get('imagery') or {};gallery=work/'gallery';gallery.mkdir(exist_ok=True)
    atomic_json(gallery/'presets.json',catalog(image.get('layer_id')))
