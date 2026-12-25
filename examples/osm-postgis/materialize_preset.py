#!/usr/bin/env python3
"""Validate built-in Monaco project drafts and materialize an operator config.

No network/DB calls; only documented presentation fields are copied. Source
catalog, layer identity, paths, table/DSN bindings and attribution stay intact.
"""
from __future__ import annotations
import argparse, copy, json, math, sys
from pathlib import Path

HERE=Path(__file__).resolve().parent
PRESETS=("russian-topo","osm-overview","usgs-civil","european-topo")
# These two hidden configured sources are optional only for non-Russian drafts.
PAPER_LAYERS={"paper-background","hillshade-light","rural-settlement"}

def check(ok,msg):
    if not ok: raise ValueError(msg)

def number(v,lo,hi):
    return type(v) in (float,int) and math.isfinite(v) and lo<=v<=hi

def rgba(c):
    return isinstance(c,list) and len(c)==4 and all(number(v,0,1) for v in c)

def keys(obj,allowed,required=()):
    return isinstance(obj,dict) and set(obj)<=set(allowed) and set(required)<=set(obj)

def validate_style(s):
    basic={'fill','stroke','point','width','radius','generalize'}
    check(keys(s,basic|{'label','dash','casing','symbol','hatch','pattern','civil_symbols','civil_symbols_monochrome','civil_symbols_fallback','feature_zoom','road_attributes','line_options','road_options','point_outline','feature_fill','spatial_mask','building_aggregation'},basic),'invalid style keys')
    check(all(rgba(s[k]) for k in ('fill','stroke','point')),'invalid RGBA')
    check(number(s['width'],0,64) and number(s['radius'],0,64) and type(s['generalize']) is bool,'invalid size/generalize')
    for k in ('civil_symbols','civil_symbols_monochrome','civil_symbols_fallback','road_attributes'):
        if k in s:check(type(s[k]) is bool,'invalid boolean '+k)
    if 'line_options' in s:
        o=s['line_options'];check(keys(o,('cap','join','miter_limit','width_stops'),('cap','join','miter_limit','width_stops')) and o['cap'] in ('butt','round','square') and o['join'] in ('round','bevel','miter') and number(o['miter_limit'],1,4),'invalid line options')
        stops=o['width_stops'];check(isinstance(stops,list) and len(stops)<=12 and all(isinstance(v,list) and len(v)==2 and type(v[0]) is int and 0<=v[0]<=22 and number(v[1],.25,2) for v in stops) and all(a[0]<b[0] for a,b in zip(stops,stops[1:])),'invalid line zoom stops')
    if 'road_options' in s:
        o=s['road_options'];check(keys(o,('max_width_px','width_from_tags','arrows_min_zoom','bridge_extra_px'),('max_width_px','width_from_tags','arrows_min_zoom','bridge_extra_px')) and number(o['max_width_px'],.5,18) and type(o['width_from_tags']) is bool and (o['arrows_min_zoom'] is None or type(o['arrows_min_zoom']) is int and 0<=o['arrows_min_zoom']<=22) and number(o['bridge_extra_px'],0,3),'invalid road options')
    if 'point_outline' in s:
        o=s['point_outline'];check(keys(o,('width','color'),('width','color')) and number(o['width'],0,4) and rgba(o['color']),'invalid point outline')
    if 'spatial_mask' in s:
        m=s['spatial_mask'];text=lambda v:isinstance(v,str) and 0<len(v.encode('utf-8'))<=128 and all(ord(c)>=32 and not 127<=ord(c)<=159 for c in v)
        check('pattern' not in s and keys(m,('sources','invert','inside_fill','inside_stroke'),('sources',)) and type(m.get('invert',False)) is bool and isinstance(m['sources'],list) and 1<=len(m['sources'])<=4,'invalid spatial mask')
        check(any(k in m and rgba(m[k]) for k in ('inside_fill','inside_stroke')) and all(rgba(m[k]) for k in ('inside_fill','inside_stroke') if k in m),'invalid spatial mask color')
        import re
        for source in m['sources']:
            check(keys(source,('layer_id','operation','filter','buffer_m','min_zoom','max_zoom'),('layer_id',)) and isinstance(source['layer_id'],str) and re.fullmatch('[a-zA-Z0-9_-]{1,80}',source['layer_id']) and source.get('operation','include') in ('include','exclude') and number(source.get('buffer_m',0),0,100) and type(source.get('min_zoom',0)) is int and type(source.get('max_zoom',22)) is int and 0<=source.get('min_zoom',0)<=source.get('max_zoom',22)<=22,'invalid mask source')
            f=source.get('filter')
            if f is not None:check(keys(f,('field','op','values'),('field','values')) and text(f['field']) and f.get('op','in') in ('in','not_in') and isinstance(f['values'],list) and 1<=len(f['values'])<=64 and all(text(v) for v in f['values']),'invalid mask filter')
        check(any(src.get('operation','include')=='include' for src in m['sources']),'mask needs included source')
    if 'building_aggregation' in s:
        a=s['building_aggregation'];required={'min_zoom','max_zoom','cell_px','gap_px','max_footprint_px','barrier_width_px','reference_latitude'}
        check(keys(a,required|{'min_scale_denominator','separate_feature_fill'},required)
              and type(a['min_zoom']) is int and type(a['max_zoom']) is int and 0<=a['min_zoom']<=a['max_zoom']<=22
              and a['cell_px'] in (.5,1,2) and type(a['cell_px']) in (int,float) and number(a['gap_px'],0,4)
              and number(a['max_footprint_px'],2,16) and number(a['barrier_width_px'],0,8)
              and number(a['reference_latitude'],-85,85)
              and (a.get('min_scale_denominator') is None or number(a['min_scale_denominator'],100,500_000_000))
              and type(a.get('separate_feature_fill',False)) is bool,'invalid building aggregation')
    if 'feature_fill' in s:
        check('pattern' not in s,'categorical fill and pattern are mutually exclusive')
        f=s['feature_fill'];key=lambda k:isinstance(k,str) and 0<len(k.encode('utf-8'))<=128 and all(ord(c)>=32 and not 127<=ord(c)<=159 for c in k)
        check(keys(f,('field','categories'),('field','categories')) and key(f['field']) and isinstance(f['categories'],dict) and len(f['categories'])<=64 and all(key(k) and rgba(v) for k,v in f['categories'].items()),'invalid categorical fill')
    if 'feature_zoom' in s:
        f=s['feature_zoom'];r=lambda v:isinstance(v,list) and len(v)==2 and all(type(n) is int for n in v) and 0<=v[0]<=v[1]<=22
        check(keys(f,('field','default_range','categories'),('field','default_range','categories')) and isinstance(f['field'],str) and 0<len(f['field'])<=128 and r(f['default_range']) and isinstance(f['categories'],dict) and len(f['categories'])<=64 and all(isinstance(k,str) and 0<len(k)<=128 and r(v) for k,v in f['categories'].items()),'invalid feature zoom')

    if 'dash' in s:
        d=s['dash'];check(isinstance(d,list) and len(d)==2 and all(number(v,.5,256) for v in d),'invalid dash')
    if 'casing' in s:
        c=s['casing'];check(keys(c,('width','color'),('width','color')) and number(c['width'],s['width'],64) and rgba(c['color']),'invalid casing')
    if 'symbol' in s:
        d=s['symbol'];check(keys(d,('shape','anchor'),('shape','anchor')) and d['shape'] in ('circle','square','triangle','diamond') and d['anchor'] in ('center','bottom'),'invalid marker')
    if 'hatch' in s:
        h=s['hatch'];check(keys(h,('color','spacing','width','angle'),('color','spacing','width','angle')) and rgba(h['color']) and number(h['spacing'],2,64) and number(h['width'],.5,8) and h['width']<=h['spacing'] and number(h['angle'],0,180),'invalid hatch')
    if 'pattern' in s:
        import re
        p=s['pattern'];check(keys(p,('asset_id','size','gap','angle','opacity'),('asset_id','size','gap','angle','opacity')) and isinstance(p['asset_id'],str) and re.fullmatch('[a-f0-9]{64}',p['asset_id']) and number(p['size'],2,128) and number(p['gap'],0,128) and number(p['angle'],0,360) and number(p['opacity'],0,1),'invalid pattern reference')
    if 'label' in s:
        r=s['label'];req={'field','size','color','halo','halo_width','placement','suffix','repeat_distance','min_zoom','max_zoom'}
        check(keys(r,req|{'priority_field','font_family','font_weight','font_slant'},req) and r['field'] in ('name','ELEV') and r['placement'] in ('point','line','polygon','auto') and isinstance(r['suffix'],str) and len(r['suffix'])<=40,'invalid label field or attributes')
        check(r.get('font_family','dejavu_sans') in ('dejavu_sans','dejavu_serif','liberation_sans','liberation_serif','noto_sans','dejavu_sans_condensed','dejavu_serif_condensed','dejavu_sans_mono','liberation_mono','noto_serif') and r.get('font_weight','regular') in ('regular','bold') and r.get('font_slant','normal') in ('normal','italic'),'invalid font')
        check(number(r['size'],8,32) and rgba(r['color']) and rgba(r['halo']) and number(r['halo_width'],0,3),'invalid label appearance')
        check(r['repeat_distance']==0 or number(r['repeat_distance'],96,1024),'invalid label repeat distance')
        check(type(r['min_zoom']) is int and type(r['max_zoom']) is int and 0<=r['min_zoom']<=r['max_zoom']<=22,'invalid label zoom interval')

def flattened(nodes,depth=0,group_ids=None):
    if group_ids is None:group_ids=set()
    check(isinstance(nodes,list) and depth<9,'invalid group hierarchy')
    out=[]
    for node in nodes:
        check(isinstance(node,dict),'invalid node')
        if node.get('kind')=='group':
            check(keys(node,('kind','id','title','children'),('kind','id','title','children')) and isinstance(node['id'],str) and node['id'].startswith('preset-') and node['id'] not in group_ids and isinstance(node['title'],str),'invalid preset group')
            group_ids.add(node['id']);out.extend(flattened(node['children'],depth+1,group_ids))
        else:
            required={'kind','id','title','source_id','style','visible','opacity','min_zoom','max_zoom'}
            check(keys(node,required|{'hillshade'},required) and node['kind']=='layer','only configured-layer nodes allowed')
            out.append(node)
    return out

def preserve_base_style(base_style,preset_style):
    # Base options are trusted operator-provided engine configuration. Do not
    # discard geometry/decluttering policy or font choice when changing only
    # the cartographic palette; the preset's explicit options still win.
    style=copy.deepcopy(preset_style)
    for key in ('generalization','building_aggregation','point_declutter','feature_zoom'):
        if key in base_style and key not in style:style[key]=copy.deepcopy(base_style[key])
    if style.get('label') and base_style.get('label'):
        for key in ('font_family','font_weight','font_slant','priority_field'):
            if key in base_style['label'] and key not in style['label']:style['label'][key]=copy.deepcopy(base_style['label'][key])
    return style

def materialize(base,draft):
    check(keys(draft,('title','view','sources','nodes'),('title','view','sources','nodes')) and isinstance(draft['title'],str) and draft['title'].strip(),'invalid preset draft')
    check(draft['view']==base['view'],'presets cannot relocate the example')
    ids=[l['id'] for l in base['layers']]
    check(len(ids)==len(set(ids)) and len(ids)>0,'duplicate/empty base layers')
    # Only these known Russian example aliases may be omitted. Other
    # presets keep their original 26 sources and never activate the extras.
    regular_ids=[id for id in ids if id not in PAPER_LAYERS]
    configured=lambda names:[{'kind':'configured','id':id,'layer_id':id} for id in names]
    check(draft['sources'] in (configured(ids),configured(regular_ids)),'preset cannot replace or widen source catalog')
    selected=[s['id'] for s in draft['sources']]
    nodes=flattened(draft['nodes']);check([n['id'] for n in nodes]==selected,'preset layer ordering or membership changed')
    config=copy.deepcopy(base)
    for layer in config['layers']:
        if layer['id'] not in selected:layer['visible']=False
    kept=[layer for layer in config['layers'] if layer['id'] in selected]
    for layer,node in zip(kept,nodes):
        id=layer['id'];check(node['source_id']==id and node['title']==layer['title'],'preset cannot remap source/title')
        check(type(node['visible']) is bool and number(node['opacity'],0,1),'invalid visibility or opacity')
        check(type(node['min_zoom']) is int and type(node['max_zoom']) is int and layer.get('min_zoom',0)<=node['min_zoom']<=node['max_zoom']<=layer.get('max_zoom',22),'preset cannot widen configured zoom range')
        validate_style(node['style']);label=node['style'].get('label')
        if 'spatial_mask' in node['style']:
            check(all(src['layer_id']!=id and src['layer_id'] in ids and base['layers'][ids.index(src['layer_id'])]['kind'] not in ('raster','hillshade') for src in node['style']['spatial_mask']['sources']),'invalid spatial mask layer reference')
        if label:
            check(node['min_zoom']<=label['min_zoom']<=label['max_zoom']<=node['max_zoom'],'label zoom outside layer')
            check((id in ('index-contours','heights') and label['field']=='ELEV') or (id not in ('index-contours','heights') and label['field']=='name'),'label uses unavailable field')
        for k in ('visible','opacity','min_zoom','max_zoom'):layer[k]=node[k]
        if 'hillshade' in node:
            h=node['hillshade']
            check(layer['kind']=='hillshade' and keys(h,('mode','algorithm','blend','z_factor','scale','compute_edges'),('mode','algorithm','blend','z_factor','compute_edges')),'invalid preset hillshade')
            check(h['mode'] in ('regular','combined','multidirectional','igor') and h['algorithm'] in ('horn','zevenbergen_thorne') and h['blend'] in ('grayscale','overlay') and number(h['z_factor'],.01,100) and type(h['compute_edges']) is bool and ('scale' not in h or number(h['scale'],.01,1000)),'invalid hillshade options')
            layer['hillshade']=copy.deepcopy(h)
        if layer['kind'] not in ('raster','hillshade'):layer['style']=preserve_base_style(layer.get('style',{}),node['style'])
    return config

def read(path):
    def no_dupes(pairs):
        d={}
        for k,v in pairs:
            check(k not in d,'duplicate JSON key '+k);d[k]=v
        return d
    return json.loads(path.read_text(encoding='utf-8'),object_pairs_hook=no_dupes,parse_constant=lambda k:(_ for _ in ()).throw(ValueError('non-finite JSON value '+k)))

def load(slug):
    check(slug in PRESETS,'unknown preset');return read(HERE/'presets'/(slug+'.json'))

def main():
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument('--preset',choices=PRESETS);ap.add_argument('--validate',action='store_true',help='validate every preset; no writes');ap.add_argument('--list',action='store_true');ap.add_argument('--draft',action='store_true',help='write enriched project payload instead of standalone operator config');ap.add_argument('--force',action='store_true',help='replace a changed generated preset file');args=ap.parse_args()
    base=read(HERE/'config.json')
    if args.draft and not args.preset:ap.error('--draft needs --preset')
    if args.list:
        for slug in PRESETS:print(slug,'—',load(slug)['title'])
    if args.validate:
        for slug in PRESETS:
            config=materialize(base,load(slug));print(f'{slug}: {len(config["layers"])} layers, source catalog unchanged')
    if args.preset:
        draft=load(args.preset);config=materialize(base,draft)
        if args.draft:
            result=copy.deepcopy(draft)
            by_id={layer['id']:layer for layer in config['layers']}
            for node in flattened(result['nodes']):
                layer=by_id[node['id']]
                if layer['kind'] not in ('raster','hillshade'):node['style']=layer['style']
            dest=HERE/('draft.'+args.preset+'.json')
        else:result=config;result['builtin_preset']=args.preset;dest=HERE/('config.'+args.preset+'.json')
        serialized=json.dumps(result,indent=2,ensure_ascii=False,allow_nan=False)+'\n'
        if dest.exists():
            check(not dest.is_symlink(),'refuse symlink output');old=dest.read_text(encoding='utf-8');check(old==serialized or args.force,'generated file differs; use --force to replace it')
            if old==serialized:print(dest.name+' unchanged');return
        dest.write_text(serialized,encoding='utf-8');print('Wrote',dest.name)
    if not (args.preset or args.validate or args.list):ap.error('choose --preset, --validate, or --list')

if __name__=='__main__':
    try:main()
    except (ValueError,OSError) as exc:print(str(exc),file=sys.stderr);sys.exit(1)
