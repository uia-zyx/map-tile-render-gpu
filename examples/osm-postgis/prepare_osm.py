#!/usr/bin/env python3
"""Read pinned OSM PBF with GDAL, write bounded CSV staging files.
No DB access here, no raw other_tags / contact fields persisted.
"""
import csv,json,pathlib,re,subprocess,sys
source=pathlib.Path(sys.argv[1]).resolve();out=pathlib.Path(sys.argv[2]).resolve()
assert source.is_file() and source.stat().st_size<=20*1024*1024, 'expected small local PBF'
out.mkdir(parents=True,exist_ok=True)
def tag(props,key):
    if props.get(key):return str(props[key])[:256]
    # GDAL's default hstore other_tags only used to read a non-sensitive category.
    other=props.get('other_tags') or ''
    hit=re.search(r'(?:^|,)\s*"'+re.escape(key)+r'"=>"([^"\\]*)"',other)
    return hit.group(1)[:256] if hit else ''
def classify(layer,p):
    if layer=='points':
        for k in ('place','amenity','tourism','historic','railway','natural','man_made','building','leisure','landuse','highway','barrier'):
            value=tag(p,k)
            if value:return k,value
        return 'other',''
    if layer=='lines':
        for k,kind in [('highway','road'),('railway','rail'),('waterway','waterway'),('barrier','barrier')]:
            value=tag(p,k)
            if value:return kind,value
        return 'other',''
    if tag(p,'building') and tag(p,'building')!='no':return 'building',tag(p,'building')
    natural=tag(p,'natural');landuse=tag(p,'landuse');leisure=tag(p,'leisure')
    if natural in ('water','bay','wetland') or landuse in ('reservoir','basin') or tag(p,'waterway')=='riverbank':return 'water',natural or landuse
    if natural in ('wood','grassland','scrub','heath') or landuse in ('forest','grass','meadow','recreation_ground','orchard') or leisure in ('park','garden','nature_reserve','golf_course'):return 'green',natural or landuse or leisure
    if landuse:return 'landuse',landuse
    if natural:return 'natural',natural
    return 'other',''
for layer,target in [('points','points'),('lines','lines'),('multipolygons','areas')]:
    raw=out/(layer+'.geojson')
    subprocess.run(['ogr2ogr','-f','GeoJSON',str(raw),str(source),layer,'-lco','RFC7946=YES'],check=True)
    data=json.loads(raw.read_text())
    features=data['features'];assert 0<len(features)<=100_000,'unexpected OSM layer size'
    ids=set()
    with (out/(target+'.csv')).open('w',newline='',encoding='utf-8') as file:
        writer=csv.writer(file)
        for f in features:
            p=f.get('properties') or {};g=f.get('geometry')
            if not g:continue
            if layer=='points':identifier='n'+str(p['osm_id'])
            elif layer=='lines':identifier='w'+str(p['osm_id'])
            else:identifier=('r'+str(p['osm_id'])) if p.get('osm_id') else ('w'+str(p['osm_way_id']))
            assert identifier not in ids,identifier;ids.add(identifier)
            kind,category=classify(layer,p)
            writer.writerow([identifier,str(p.get('name') or '')[:256],kind,category,json.dumps(g,separators=(',',':'))])
    print(f'{target}: {len(ids)} actual OSM geometries')
