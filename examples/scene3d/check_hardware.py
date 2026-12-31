#!/usr/bin/env python3
"""Verify native 3D capability, not just nvidia-smi or Vulkan ICD existence."""
import argparse
import json
import urllib.request

VENDORS={'nvidia':0x10de,'amd':0x1002,'intel':0x8086}

def check(value,vendor='any'):
    adapter=value.get('adapter') or {}
    if (value.get('enabled') is not True or value.get('pbr') is not True or
        value.get('renderer')!='wgpu-vulkan-hardware' or adapter.get('hardware') is not True or
        str(adapter.get('backend','')).lower()!='vulkan'):
        raise ValueError(f'Native 3D hardware Vulkan/PBR unavailable (renderer={value.get("renderer")}, adapter={adapter.get("name")})')
    if vendor!='any' and adapter.get('vendor')!=VENDORS[vendor]:raise ValueError(f'Expected physical {vendor} adapter, got vendor {adapter.get("vendor")}')
    return {'renderer':value['renderer'],'adapter':adapter,'pbr':True,'hardware_confirmed':True}

def run(url,vendor):
    with urllib.request.urlopen(url.rstrip('/')+'/tiles3d/capabilities',timeout=15) as response:
        return check(json.load(response),vendor)

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--url',default='http://127.0.0.1:8080');p.add_argument('--vendor',choices=['any',*VENDORS],default='any');a=p.parse_args()
    try:print(json.dumps(run(a.url,a.vendor),ensure_ascii=False))
    except (OSError,ValueError) as e:raise SystemExit(str(e))
if __name__=='__main__':main()
