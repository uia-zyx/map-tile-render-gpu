#!/usr/bin/env python3
"""Read pinned OSM PBF with GDAL, write bounded CSV staging files.
Keep thematic cartographic attributes, never raw other_tags/contact information.
"""
import csv,json,pathlib,re,subprocess,sys

# Exact normalized, bounded, useful OSM tags. Do not copy contact, address
# house number, user, freeform note/description or arbitrary keys into tiles.
THEMATIC = frozenset('name name:ru name:en name:fr ref highway railway waterway barrier natural landuse leisure amenity tourism historic man_made building building:levels building:part building:material building:fireproof fireproof height ele population aeroway public_transport shop office healthcare emergency sport military boundary place power water wetland surface smoothness tracktype lanes maxspeed bridge tunnel layer lit oneway access wheelchair route crossing shelter entrance religion denomination roof:shape roof:levels embankment cutting intermittent width tidal construction service network cycleway footway aerialway traffic_calming historic:period admin_level junction motorroad maxweight maxheight maxwidth vehicle motor_vehicle bicycle foot sidewalk cycleway:left cycleway:right lanes:forward lanes:backward turn:lanes seasonal ford toll access:conditional service:vehicle designation incline segregated sidewalk:left sidewalk:right'.split())
HSTORE = re.compile(r'(?:^|,)\s*"((?:[^"\\]|\\.)*)"=>"((?:[^"\\]|\\.)*)"')
def unescape(value):
    return re.sub(r'\\(.)',r'\1',value)
def thematic(props):
    result={}
    for key,value in HSTORE.findall(props.get('other_tags') or ''):
        key=unescape(key)
        if key in THEMATIC:result[key]=unescape(value)[:256]
    for key in THEMATIC:
        if props.get(key) is not None and props[key]!='':
            result[key]=str(props[key])[:256]
    return {k:v.replace('\x00','') for k,v in sorted(result.items()) if v}
def classify(layer,p):
    def tag(key):return p.get(key,'')
    if layer=='points':
        if tag('highway') in ('bus_stop','elevator','platform','traffic_signals'):return 'transport',tag('highway')
        for k in ('place','amenity','tourism','historic','railway','natural','man_made','building','leisure','landuse','highway','barrier','public_transport','shop','office','healthcare','emergency','aeroway','power','entrance','sport'):
            value=tag(k)
            if value:return k,value
        return 'other',''
    if layer=='lines':
        if tag('natural')=='coastline':return 'coastline','coastline'
        for k,kind in [('highway','road'),('railway','rail'),('waterway','waterway'),('barrier','barrier'),('aerialway','aerialway'),('aeroway','aeroway'),('power','power'),('man_made','man_made'),('natural','natural'),('boundary','boundary'),('public_transport','public_transport'),('leisure','leisure')]:
            value=tag(k)
            if value:return kind,value
        return 'other',''
    if tag('building') and tag('building')!='no':return 'building',tag('building')
    if tag('building:part') and tag('building:part')!='no':return 'building_part',tag('building:part')
    natural=tag('natural');landuse=tag('landuse');leisure=tag('leisure')
    if natural in ('water','bay','wetland') or landuse in ('reservoir','basin') or tag('waterway')=='riverbank' or leisure=='swimming_pool' or tag('amenity')=='fountain':return 'water',natural or landuse or tag('waterway') or leisure or tag('amenity')
    if natural in ('wood','grassland','scrub','heath','shrubbery') or landuse in ('forest','grass','meadow','recreation_ground','orchard') or leisure in ('park','garden','nature_reserve','golf_course'):return 'green',natural or landuse or leisure
    if landuse:return 'landuse',landuse
    if natural:return 'natural',natural
    for k in ('amenity','leisure','tourism','historic','aeroway','man_made','railway','sport','boundary','place','power','public_transport','shop','office'):
        if tag(k):return k,tag(k)
    return 'other',''

def priority(kind,category,name,tags):
    if kind=='place' and category in ('city','town'):return 100
    if kind=='amenity' and category in ('hospital','clinic'):return 98
    if kind=='railway' and category in ('station','halt'):return 96
    if kind in ('natural','man_made') and category in ('peak','spring','water_well','water_tower','lighthouse'):return 92
    if kind=='amenity' and category in ('university','place_of_worship'):return 90
    if kind=='historic' and category in ('castle','monument','memorial'):return 80
    if kind=='place':return 75
    if category in ('bus_stop','platform','train_station_entrance','pharmacy','police','fire_station','fuel','school','library','townhall','theatre'):return 70
    if kind=='tourism' and category in ('museum','viewpoint','attraction'):return 65
    if kind=='road':return {'motorway':94,'trunk':90,'primary':85,'secondary':75,'tertiary':65,'residential':44,'service':30}.get(category,28)
    if category in ('bench','waste_basket','bollard','kerb','tree','street_lamp','crossing','give_way'):return 6
    return 40 if name else 15

def extract(source,out):
    source=pathlib.Path(source).resolve();out=pathlib.Path(out).resolve()
    assert source.is_file() and source.stat().st_size<=20*1024*1024, 'expected small local PBF'
    out.mkdir(parents=True,exist_ok=True)
    for layer,target in [('points','points'),('lines','lines'),('multipolygons','areas')]:
        raw=out/(layer+'.geojson')
        subprocess.run(['ogr2ogr','-f','GeoJSON',str(raw),str(source),layer,'-lco','RFC7946=YES'],check=True)
        data=json.loads(raw.read_text());features=data['features'];assert 0<len(features)<=100_000,'unexpected OSM layer size'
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
                tags=thematic(p);kind,category=classify(layer,tags)
                name=tags.get('name') or tags.get('name:ru') or tags.get('name:en') or (tags.get('ref','') if kind in ('road','rail') else '')
                writer.writerow([identifier,name,kind,category,json.dumps(g,separators=(',',':')),json.dumps(tags,ensure_ascii=False,separators=(',',':')),priority(kind,category,name,tags)])
        print(f'{target}: {len(ids)} actual OSM geometries')
if __name__=='__main__':extract(sys.argv[1],sys.argv[2])
