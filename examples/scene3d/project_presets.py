#!/usr/bin/env python3
"""Provision editable RustMap projects via existing local revision-checked API.

No PBF/DEM copies, no direct writes to the project store, no edits to an
existing project. Camera presets are deliberately a separate example catalog.
"""
from __future__ import annotations

import argparse
import copy
import json
from pathlib import Path
import re
import urllib.error
import urllib.parse
import urllib.request
from scene_catalog import profiles
from regional_sources import sha,atomic_json


class Api:
    def __init__(self, base):
        u=urllib.parse.urlsplit(base)
        if u.scheme!='http' or u.hostname not in ('127.0.0.1','localhost','renderer','::1') or u.path not in ('','/') or u.query or u.fragment or u.username:
            raise ValueError('Provisioning is for the isolated loopback/Compose example server only')
        self.base=base.rstrip('/')
    def call(self,path,method='GET',body=None,revision=None):
        data=json.dumps(body,ensure_ascii=False,separators=(',',':')).encode('utf-8') if body is not None else None
        if data and len(data)>256*1024:raise ValueError('Project draft exceeds native API limit')
        headers={'Content-Type':'application/json'}
        if revision:headers['If-Match']='"'+revision+'"'
        request=urllib.request.Request(self.base+path,data=data,headers=headers,method=method)
        try:
            with urllib.request.urlopen(request,timeout=120) as response:
                value=response.read(2*1024*1024+1)
                if len(value)>2*1024*1024:raise ValueError('Oversized project API response')
                return json.loads(value)
        except urllib.error.HTTPError as error:
            raise ValueError(f'Native project API {method} {path}: HTTP {error.code}') from error


def rgb(code):return [int(code[i:i+2],16) for i in (1,3,5)]


def styled(draft,profile):
    """Use a cloned canonical native draft, preserving source alias and order.
    Reusable linked styles are copied definitions; leaves stay independently editable.
    """
    out=copy.deepcopy(draft);out['title']=profile['title'];palette=profile['colors'];library=[];groups=[]
    def group_for(id):
        if id=='real-imagery':return ('scene-group-imagery','Импортированная подложка / Input imagery')
        if id in ('land','sea','urban','forest','parks','rock','water'):return ('scene-group-surface','Поверхность и вода / Ground and water')
        if id in ('major-roads','minor-roads','paths','streams'):return ('scene-group-network','Дороги и водотоки / Networks')
        if id=='buildings':return ('scene-group-buildings','Здания и части / Buildings')
        return ('scene-group-detail','Растительность и детали / Vegetation and details')
    used_palette=[];nodes=out.get('nodes',[])
    if not nodes or any(n.get('kind')!='layer' for n in nodes):raise ValueError('Expected a flat cloned configured example draft')
    for node in nodes:
        id=node['id'];style=node['style'];color=palette.get(id)
        if color and id!='real-imagery':
            c=rgb(color);normalized=[x/255 for x in c]
            for k in ('fill','stroke','point'):
                if isinstance(style.get(k),list) and len(style[k])==4:style[k]=normalized+[style[k][3]]
            if style.get('scene3d'):
                # Preserve actual vertex/texture colors on discrete models. The
                # universal palette adjusts surfaces, not inferred species/traffic.
                style['scene3d']['color']=c
            used_palette.append(normalized+[1.0])
        if id!='real-imagery' and len(library)<48:
            library.append({'id':'style-'+id,'title':node['title'],'style':copy.deepcopy(style)})
        group_id,title=group_for(id)
        # Group only contiguous layers so there is no hidden render-order change.
        if not groups or groups[-1]['id'].split('-seq-')[0]!=group_id:
            groups.append({'kind':'group','id':group_id+'-seq-'+str(len(groups)),'title':title,'children':[]})
        groups[-1]['children'].append(node)
    if not used_palette:
        # Natural palette reflects the actual prepared base rather than inventing colors.
        used_palette=[n['style']['fill'] for n in nodes if n['id']!='real-imagery' and isinstance(n['style'].get('fill'),list) and len(n['style']['fill'])==4 and n['style']['fill'][3]>0]
    out['nodes']=groups;out['style_library']=library
    if used_palette:out['palettes']=[{'id':'scene-palette','title':profile['title'],'colors':used_palette[:32]}]
    return out


def prove_fixture(api,manifest_path):
    manifest=json.loads(manifest_path.read_text(encoding='utf-8'));cfg_path=manifest_path.parent/'config.json'
    expected=manifest.get('files',{}).get('config.json',{}).get('sha256')
    if not expected or sha(cfg_path)!=expected:raise ValueError('Prepared example config checksum is missing or changed; rerun prepare')
    config=json.loads(cfg_path.read_text(encoding='utf-8'));health=api.call('/healthz');layers=api.call('/layers')
    ids=[l['id'] for l in config['layers']]
    observed=[l.get('id') for l in layers] if isinstance(layers,list) else []
    actual=health.get('view') or {};view=config.get('view') or {}
    if (health.get('public_viewer') is not False or observed!=ids or health.get('attribution')!=config.get('attribution')
        or any(actual.get(k)!=view.get(k) for k in ('lon','lat','zoom'))):raise ValueError('Native server does not match prepared example metadata; no project writes attempted')
    return manifest,ids


def provision(base,manifest_path,api=None):
    api=api or Api(base);manifest,ids=prove_fixture(api,manifest_path);stock=api.call('/api/projects')
    if stock.get('enabled') is not True:raise ValueError('Isolated project storage disabled; set MAP_PROJECTS_DIR to example project store')
    existing={p.get('id') for p in stock.get('projects',[])};result=[]
    for profile in profiles():
        key=profile['id'];path='/api/projects/'+key
        if key in existing:
            saved=api.call(path);result.append({'id':key,'title':saved.get('active',{}).get('title',profile['title']),'state':'preserved-existing','revision':saved.get('revision'),'url':'/?project='+key});continue
        # Create is distinct from activation in the existing API. Never PUT an
        # existing user project, even if its title happens to match a preset.
        created=api.call(path,'POST',{'title':profile['title'],'clone_configured':True})
        rev=created.get('revision');draft=created.get('active')
        if not isinstance(rev,str) or not re.fullmatch(r'[1-9][0-9]{0,19}-[a-f0-9]{64}',rev):raise ValueError(f'Native project {key} has no revision; no style overwrite attempted')
        if not isinstance(draft,dict) or [s.get('layer_id') for s in draft.get('sources',[])]!=ids:raise ValueError(f'New project {key} is not cloned from the prepared source aliases')
        activated=api.call(path,'PUT',styled(draft,profile),rev)
        if activated.get('applied') is not True or activated.get('revision')==rev:raise ValueError(f'Native project {key} did not confirm style activation')
        result.append({'id':key,'title':profile['title'],'state':'created','revision':activated['revision'],'url':'/?project='+key})
    out={'version':1,'source_sha256':manifest['source']['osm']['sha256'],'projects':result,'default_url':'/?project=scene-natural'}
    atomic_json(manifest_path.parent/'gallery'/'projects.json',out)
    return out


def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('base');p.add_argument('--manifest',type=Path,required=True);a=p.parse_args()
    result=provision(a.base,a.manifest.resolve());print(json.dumps(result,ensure_ascii=False,indent=2));print('Open '+a.base.rstrip('/')+result['default_url'])
if __name__=='__main__':main()
