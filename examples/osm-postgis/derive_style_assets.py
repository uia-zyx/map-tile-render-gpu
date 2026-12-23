#!/usr/bin/env python3
"""Reproduce the two small style-specific vector layers from shipped sources.

Uses GDAL to read the pinned public OSM PBF, discards unneeded raw tags.
Writes into an explicit output directory; never modifies the database.
"""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile

p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--data',type=Path,default=Path(__file__).parent/'data')
p.add_argument('--out',type=Path,required=True,help='directory for the two derived GeoJSON files')
a=p.parse_args()
a.out.mkdir(parents=True,exist_ok=True)
with tempfile.TemporaryDirectory() as work:
    raw=Path(work)/'lines.geojson'
    subprocess.run(['ogr2ogr','-f','GeoJSON',str(raw),str(a.data/'monaco-261222.osm.pbf'),'lines','-lco','RFC7946=YES'],check=True)
    coast=[]
    for f in json.loads(raw.read_text())['features']:
        props=f.get('properties') or {};tags=props.get('other_tags') or ''
        if props.get('natural')=='coastline' or '"natural"=>"coastline"' in tags:
            if f['geometry']['type'] not in ('LineString','MultiLineString'):raise ValueError('coastline geometry must be linear')
            coast.append({'type':'Feature','geometry':f['geometry'],'properties':{'id':f'w{props["osm_id"]}','kind':'coastline','name':props.get('name') or ''}})
    if len(coast)!=23:raise ValueError('unexpected pinned coastline count')
    (a.out/'monaco-coastline.geojson').write_text(json.dumps({'type':'FeatureCollection','features':coast},ensure_ascii=False,separators=(',',':'))+'\n')
index=json.loads((a.data/'monaco-contours.geojson').read_text())
index['features']=[f for f in index['features'] if f['properties']['ELEV']%100==0]
if len(index['features'])!=22:raise ValueError('unexpected pinned index contour count')
(a.out/'monaco-index-contours.geojson').write_text(json.dumps(index,ensure_ascii=False,separators=(',',':'))+'\n')
print('23 actual OSM coastline features; 22 index contours (100 m)')
