"""GDAL OSM streaming feature decoder. Retain all emitted features incl collections.
No intermediate GeoJSON/GPKG. Original raw PBF remains the authoritative node/relation source.
"""
import json
import math
from pathlib import Path
import sys
from osgeo import gdal, ogr, osr

def first(tags, keys):
    return next((tags[k] for k in keys.split() if tags.get(k)), "")

def classify(family, t):
    if family == "point":
        if t.get("highway") in {"bus_stop","elevator","platform","traffic_signals"}:
            return "transport",t["highway"]
        keys="place amenity tourism historic railway natural man_made building leisure landuse highway barrier public_transport shop office healthcare emergency aeroway power entrance sport"
    elif family == "line":
        if t.get("natural")=="coastline":return "coastline","coastline"
        keys="highway railway waterway barrier aerialway aeroway power man_made natural boundary public_transport leisure route"
    elif family == "polygon":
        if t.get("building") not in (None,"","no"):return "building",t["building"]
        if t.get("building:part") not in (None,"","no"):return "building_part",t["building:part"]
        if (t.get("natural") in {"water","bay","wetland"} or t.get("landuse") in {"reservoir","basin"} or
                t.get("waterway")=="riverbank" or t.get("leisure")=="swimming_pool" or t.get("amenity")=="fountain"):
            return "water",first(t,"natural landuse waterway leisure amenity")
        if (t.get("natural") in {"wood","grassland","scrub","heath","shrubbery"} or
                t.get("landuse") in {"forest","grass","meadow","recreation_ground","orchard"} or
                t.get("leisure") in {"park","garden","nature_reserve","golf_course"}):
            return "green",first(t,"natural landuse leisure")
        keys="landuse natural amenity leisure tourism historic aeroway man_made railway sport boundary place power public_transport shop office"
    else:return "relation",t.get("type","")
    for k in keys.split():
        if t.get(k):return ({"highway":"road","railway":"rail"}.get(k,k) if family=="line" else k),t[k]
    return "other",""

def overview(f,t,k,c,g,name,transform):
    admin=t.get("admin_level") in {"2","3","4","5","6"}
    if f=="point":return k=="place" and c in {"country","state","region","province","city","town"} and bool(name)
    if f=="line":return (k=="road" and c in {"motorway","trunk","primary","secondary"}) or (k=="rail" and c=="rail") or (k=="waterway" and c=="river") or k=="coastline" or (k=="boundary" and admin)
    if f!="polygon":return False
    # Avoid projection overflow at poles; only overview is a derived, non-authoritative attribute.
    if g.GetEnvelope()[2]<-85.05112878 or g.GetEnvelope()[3]>85.05112878:return bool(admin)
    p=g.Clone()
    if p.Transform(transform)!=0:raise ValueError("polygon projection failed")
    a=p.GetArea()
    return (k=="landuse" and c=="farmland" and a>=150000) or (k in {"green","natural"} and a>=80000) or (k=="water" and a>=25000) or (k not in {"landuse","green","natural","water","building","boundary"} and admin)

def priority(k,c,name):
    if k=="place" and c in {"city","town"}:return 100
    if k=="amenity" and c in {"hospital","clinic"}:return 98
    if k=="railway" and c in {"station","halt"}:return 96
    if k in {"natural","man_made"} and c in {"peak","spring","water_well","water_tower","lighthouse"}:return 92
    if k=="place":return 75
    if k=="road":return {"motorway":94,"trunk":90,"primary":85,"secondary":75,"tertiary":65,"residential":44}.get(c,28)
    if c in {"bench","waste_basket","bollard","kerb","tree","street_lamp","crossing","give_way"}:return 6
    return 40 if name else 15

def main():
    gdal.UseExceptions()
    gdal.SetConfigOption("OGR_INTERLEAVED_READING","YES")
    source=Path(sys.argv[1])
    ds=gdal.OpenEx(str(source),gdal.OF_VECTOR,open_options=[f"CONFIG_FILE={Path(__file__).with_name('osmconf.ini')}"])
    if ds is None:raise ValueError("Failed to open PBF")
    wgs=osr.SpatialReference();wgs.ImportFromEPSG(4326);wgs.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    merc=osr.SpatialReference();merc.ImportFromEPSG(3857);merc.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    tr=osr.CoordinateTransformation(wgs,merc)
    family_of={"points":"point","lines":"line","multilinestrings":"line","multipolygons":"polygon","other_relations":"relation"}
    count=0; skipped=0
    while True:
        feat,layer=ds.GetNextFeature()
        if feat is None:break
        g=feat.GetGeometryRef()
        if g is None or g.IsEmpty():skipped+=1;continue
        family=family_of[layer.GetName()]
        t=json.loads(feat.GetField("all_tags") or "{}")
        if not isinstance(t,dict):raise ValueError("invalid GDAL OSM tag data")
        src_id=feat.GetField("osm_id")
        if family=="polygon" and feat.GetFieldIndex("osm_way_id")>=0 and feat.GetField("osm_way_id") is not None:
            prefix="w";src_id=feat.GetField("osm_way_id")
        else:prefix="n" if family=="point" else "w" if layer.GetName()=="lines" else "r"
        if src_id is None:raise ValueError("missing OSM source id")
        fid=prefix+str(src_id)
        k,c=classify(family,t)
        name=first(t,"name:ru name name:en ref" if family=="line" else "name:ru name name:en")
        env=g.GetEnvelope();bounds=[env[0],env[2],env[1],env[3]]
        if not all(math.isfinite(x) for x in bounds) or not (-180<=bounds[0]<=bounds[2]<=180 and -90<=bounds[1]<=bounds[3]<=90):
            raise ValueError(f"invalid WGS84 bounds for {fid}")
        p={**t,"id":fid,"name":name,"kind":k,"category":c,"overview":"yes" if overview(family,t,k,c,g,name,tr) else "no","label_priority":priority(k,c,first(t,"name:ru name")),"tags":t}
        print(json.dumps({"family":family,"feature_id":fid,"geometry_wkb":bytes(g.ExportToWkb(ogr.wkbNDR)).hex(),"bbox":bounds,"properties":p,"geometry_type":g.GetGeometryName()},ensure_ascii=False,separators=(",",":")))
        count+=1
    print(json.dumps({"decoded":count,"empty_geometry":skipped}),file=sys.stderr)
if __name__=="__main__":main()
