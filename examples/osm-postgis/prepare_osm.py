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

# A cartographic class, not an engineering assessment or a legal settlement
# status. Only whitelisted source attributes can supply positive evidence.
BUILT_UP=frozenset(('residential','commercial','retail','industrial','institutional','civic','education','religious'))
MASONRY=frozenset(('brick','stone','concrete','reinforced_concrete','masonry','concrete_block'))
COMBUSTIBLE=frozenset(('wood','timber','plywood','osb','chipboard','wooden','log','straw','straw_bale','thatch','reed','bamboo','plastic'))
POSITIVE=frozenset(('yes','true','1'))
QUARTER_CLASS='map:quarter_class'
QUARTER_BASIS='map:quarter_basis'

def normalized_tag(value):
    return str(value or '').strip().casefold()

def settlement_class(place):
    place=normalized_tag(place)
    if place in ('town','urban_type_settlement','urban-type_settlement','urban-type settlement'):
        return 'urban_type'
    if place in ('village','hamlet'):
        return 'rural'
    return None

def quarter_classification(tags, inherited=None):
    material=normalized_tag(tags.get('building:material'))
    explicit=[normalized_tag(tags.get(k)) for k in ('building:fireproof','fireproof') if normalized_tag(tags.get(k))]
    # A negative, nonstandard or contradictory source tag blocks the material
    # proxy. Explicit positive tags inconsistent with known combustible
    # materials also do not produce orange.
    combustible=any(normalized_tag(v) in COMBUSTIBLE for v in material.split(';'))
    if explicit and all(v in POSITIVE for v in explicit) and not combustible:
        return 'noncombustible','explicit_fireproof_tag'
    if not explicit and material in MASONRY:
        return 'noncombustible','material_proxy:'+material
    direct=settlement_class(tags.get('place'))
    if direct:
        return direct,'direct_place:'+normalized_tag(tags.get('place'))
    # A direct but unrecognized place tag (e.g. city) cannot be overridden
    # by a smaller/overlapping polygon. No proximity-based inheritance.
    if inherited in ('urban_type','rural') and not normalized_tag(tags.get('place')):
        return inherited,'contained_place_polygon'
    return 'unknown','unclassified'

def settlement_contexts(features):
    """Only explicit area boundaries with a supported place tag; never place nodes."""
    candidates=[]
    for f in features:
        tags=thematic(f.get('properties') or {})
        category=settlement_class(tags.get('place'))
        if not category:continue
        kind,_=classify('multipolygons',tags)
        geometry=f.get('geometry')
        if kind in ('place','boundary','landuse') and geometry and geometry.get('type') in ('Polygon','MultiPolygon'):
            candidates.append((category,geometry))
            if len(candidates)>64:
                print('Settlement polygons exceed 64-context limit; use direct tags only',file=sys.stderr)
                return []
    if not candidates:return []
    try:
        from osgeo import ogr
    except ImportError:
        print('GDAL Python bindings unavailable; use direct settlement tags only',file=sys.stderr)
        return []
    results=[]
    for category,geometry in candidates:
        shape=ogr.CreateGeometryFromJson(json.dumps(geometry))
        if shape and not shape.IsEmpty() and shape.IsValid():
            b=shape.GetEnvelope()
            # Do not infer across an antimeridian-spanning geometry.
            if b[1]-b[0]<180:
                results.append((category,shape,b))
    return results

def contained_settlement(geometry,contexts):
    if not contexts or geometry.get('type') not in ('Polygon','MultiPolygon'):return None
    from osgeo import ogr
    shape=ogr.CreateGeometryFromJson(json.dumps(geometry))
    if not shape or shape.IsEmpty() or not shape.IsValid():return None
    x0,x1,y0,y1=shape.GetEnvelope()
    found={category for category,area,b in contexts if b[0]<=x0<=x1<=b[1] and b[2]<=y0<=y1<=b[3] and area.Contains(shape)}
    # Different explicitly overlapping place categories are ambiguous.
    return next(iter(found)) if len(found)==1 else None

def quarter_tags(tags,kind,category,geometry,contexts=()):
    if kind!='building' and not (kind=='landuse' and category in BUILT_UP):
        return tags
    result=dict(tags)
    cls,basis=quarter_classification(tags)
    if cls=='unknown' and not normalized_tag(tags.get('place')):
        cls,basis=quarter_classification(tags,contained_settlement(geometry,contexts))
    result[QUARTER_CLASS]=cls;result[QUARTER_BASIS]=basis
    return result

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
        contexts=settlement_contexts(features) if layer=='multipolygons' else []
        if len(contexts)*len(features)>250_000:
            print('Settlement containment budget exceeded; use direct tags only',file=sys.stderr)
            contexts=[]
        ids=set()
        quarter_counts={}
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
                if layer=='multipolygons':
                    tags=quarter_tags(tags,kind,category,g,contexts)
                    if QUARTER_CLASS in tags:
                        key=(kind,tags[QUARTER_CLASS],tags[QUARTER_BASIS])
                        quarter_counts[key]=quarter_counts.get(key,0)+1
                name=tags.get('name') or tags.get('name:ru') or tags.get('name:en') or (tags.get('ref','') if kind in ('road','rail') else '')
                writer.writerow([identifier,name,kind,category,json.dumps(g,separators=(',',':')),json.dumps(tags,ensure_ascii=False,separators=(',',':')),priority(kind,category,name,tags)])
        print(f'{target}: {len(ids)} actual OSM geometries')
        for (kind,cls,basis),count in sorted(quarter_counts.items()):
            print(f'  quarter evidence {kind}: {cls} / {basis}: {count}')
if __name__=='__main__':extract(sys.argv[1],sys.argv[2])
