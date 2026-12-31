"""Small deterministic *authored* OSM corpus and actual HTTP/immutable storage CI.
No live map download or mutable upstream fixture required. Not a real locality.
"""
from __future__ import annotations
import argparse
import hashlib
import io
import json
import re
import struct
import urllib.parse
import urllib.request
from pathlib import Path
import xml.etree.ElementTree as ET

FAMILIES=("point","line","polygon","relation","quarantine")
# A test tile covers lon [0, .00549], lat [44.999767,45.003651].
Z,X,Y=16,32768,23574


def fixture(path:Path,incomplete=False):
    root=ET.Element("osm",{"version":"0.6","generator":"rustmap-authored-ci"})
    ET.SubElement(root,"bounds",{"minlat":"44.998","minlon":"-0.004","maxlat":"45.006","maxlon":"0.006"})
    coords=[
        (-.003,45.001),(.0045,45.001), # residential line crosses lon zero
        (.001,45.002),(.002,45.002),(.002,45.003),(.001,45.003), # building
        (-.0015,44.9995),(.0006,44.9995),(.0006,45.0008),(-.0015,45.0008), # water crosses both cell boundaries
        (.003,45.0016),(.0045,45.0016),(.0045,45.0025),(.003,45.0025), # east water
        (.0023,45.0022), # tagged tree
        (.003,45.0005), # tagged place
        (-.003,44.998),(.006,45.006), # full source bounds
    ]
    def tags(el,values):
        for k,v in values.items():ET.SubElement(el,"tag",{"k":k,"v":v})
    def attrs(id):return {"id":str(id),"version":"1","timestamp":"2020-01-01T00:00:00Z","changeset":"1","uid":"1","user":"RustMap CI fixture"}
    for i,(lon,lat) in enumerate(coords,1):
        n=ET.SubElement(root,"node",{**attrs(i),"lat":f"{lat:.7f}","lon":f"{lon:.7f}"})
        if i==15:tags(n,{"natural":"tree","name":"Authored tree"})
        if i==16:tags(n,{"place":"village","name":"Authored village","name:ru":"Тестовый посёлок"})
    def way(i,refs,values):
        w=ET.SubElement(root,"way",attrs(i))
        for ref in refs:ET.SubElement(w,"nd",{"ref":str(ref)})
        tags(w,values)
    way(101,[1,2],{"highway":"residential","name":"Authored crossing road","surface":"asphalt"})
    way(102,[3,4,5,6,3],{"building":"yes","height":"12","roof:shape":"flat","name":"Authored building","building:levels":"3"})
    way(103,[7,8,9,10,7],{"natural":"water","name":"Authored crossing pond"})
    way(104,[11,12,13,14,11],{"natural":"water","name":"Authored east pond"})
    r=ET.SubElement(root,"relation",attrs(201))
    ET.SubElement(r,"member",{"type":"way","ref":"101","role":"road"})
    ET.SubElement(r,"member",{"type":"node","ref":"16","role":"place"})
    tags(r,{"type":"site","name":"Authored mixed relationship"})
    if incomplete:
        r=ET.SubElement(root,"relation",attrs(202))
        ET.SubElement(r,"member",{"type":"way","ref":"999","role":"outer"})
        tags(r,{"type":"multipolygon","natural":"water","name":"Authored deliberately incomplete area"})
    ET.indent(root,space="  ")
    raw=ET.tostring(root,encoding="utf-8",xml_declaration=True)+b"\n"
    path.write_bytes(raw)
    print("Authored deterministic fixture SHA256",hashlib.sha256(raw).hexdigest())

def sha(path):return hashlib.sha256(path.read_bytes()).hexdigest()
def get(base,path):
    with urllib.request.urlopen(base.rstrip("/")+path,timeout=120) as res:
        data=res.read(16*1024*1024+1)
        if len(data)>16*1024*1024:raise AssertionError("bounded fixture response exceeded 16 MiB")
        return data,res.headers
def protobuf(data):
    def varint(i):
        n=0
        for shift in range(0,70,7):
            assert i<len(data),"truncated MVT varint"
            b=data[i];i+=1;n|=(b&127)<<shift
            if b<128:return n,i
        raise AssertionError("invalid MVT varint")
    i=0
    while i<len(data):
        key,i=varint(i);field=key>>3;wire=key&7
        assert field
        if wire==0:value,i=varint(i)
        elif wire==2:
            n,i=varint(i);assert n<=len(data)-i
            value=data[i:i+n];i+=n
        elif wire in (1,5):
            n=8 if wire==1 else 4;assert i+n<=len(data)
            value=data[i:i+n];i+=n
        else:raise AssertionError("unsupported MVT wire type")
        yield field,value

def decode_polygon_count(raw):
    count=0;names=[]
    for field,layer in protobuf(raw):
        if field!=3:continue
        fields=list(protobuf(layer))
        names.extend(v.decode() for k,v in fields if k==1)
        for k,v in fields:
            if k!=2:continue
            f=dict(protobuf(v))
            assert f.get(3)==3 and f.get(4), "water MVT must contain nonempty polygon geometry"
            count+=1
    assert names and count>=2,(names,count)
    return count

def http(base,storage,revision,output):
    from PIL import Image
    base=base.rstrip("/")
    data,_=get(base,"/healthz");health=json.loads(data);assert health["backend"]=="cpu"
    data,_=get(base,"/layers");layers={l["id"]:l for l in json.loads(data)}
    for id in ("buildings","water","minor-roads"):
        assert layers[id]["kind"]==storage,(id,layers[id]["kind"])
        # Native store metadata confirms this is the imported immutable source, not a local fallback.
        if storage!="postgis":
            assert layers[id].get("source_access")=="direct-uncached",(id,"unexpected source access")
            assert layers[id].get("source_revision")==revision,(id,"unexpected source revision")
    if storage!="postgis":
        assert not health["disk_tile_cache"]["enabled"] and not health["oblique_disk_tile_cache"]["enabled"],health
        # Native source-store requests must remain direct and uncached even
        # when the ordinary example enables persistent completed-PNG cache.
        comp=f"/composite/{Z}/{X}/{Y}.png?layers=buildings,minor-roads,water&renderer=cpu"
        first,h1=get(base,comp);second,h2=get(base,comp)
        assert h1.get("x-map-cache")==h2.get("x-map-cache")=="MISS" and first==second
    output.mkdir(parents=True,exist_ok=True)
    raw,headers=get(base,f"/tiles/buildings/{Z}/{X}/{Y}.png?renderer=cpu")
    assert headers.get_content_type()=="image/png"
    im=Image.open(io.BytesIO(raw)).convert("RGBA");assert im.size==(256,256)
    alpha=im.getchannel("A");assert alpha.getbbox() and alpha.getextrema()[0]==0 and alpha.getextrema()[1]>0
    (output/"buildings.png").write_bytes(raw)
    assert layers["water"]["mvt_eligible"],"water configured style must support geometry-only MVT"
    raw,headers=get(base,f"/mvt/water/{Z}/{X}/{Y}.pbf")
    assert headers.get_content_type()=="application/vnd.mapbox-vector-tile"
    count=decode_polygon_count(raw);(output/"water.pbf").write_bytes(raw)
    params=urllib.parse.urlencode({"layers":"buildings,minor-roads,water","tilt":45,"azimuth":135,"dem":"off","quality":"performance","light_quality":0,"weather":"clear","renderer":"raster"})
    raw,headers=get(base,f"/tiles3d/{Z}/{X}/{Y}.png?"+params)
    assert headers.get_content_type()=="image/png" and headers["x-map-3d-backend"]=="cpu-reference"
    im=Image.open(io.BytesIO(raw)).convert("RGBA");assert im.size==(256,256)
    assert len(set(im.getdata()))>4,"nonblank rendered 3D geometry required"
    if storage!="postgis":
        again,h2=get(base,f"/tiles3d/{Z}/{X}/{Y}.png?"+params)
        assert headers.get("x-map-3d-cache")==h2.get("x-map-3d-cache")=="rendered" and again==raw
    (output/"scene.png").write_bytes(raw)
    # Live GLB is independent of 3D PNG painter and must contain geometry, not only a JSON header.
    prefix=f"/scene3d/{Z}/{X}/{Y}/"
    raw,headers=get(base,prefix+"tileset.json?"+params)
    tileset=json.loads(raw);uri=tileset["root"]["content"]["uri"]
    assert uri.startswith("model.glb?"),"tileset must point to its local revision-bound model"
    raw,headers=get(base,prefix+uri)
    assert headers.get_content_type()=="model/gltf-binary"
    magic,version,length=struct.unpack_from("<4sII",raw);assert magic==b"glTF" and version==2 and length==len(raw)
    n,kind=struct.unpack_from("<I4s",raw,12);assert kind==b"JSON" and n<len(raw)
    gltf=json.loads(raw[20:20+n])
    positions=[gltf["accessors"][p["attributes"]["POSITION"]]["count"] for m in gltf["meshes"] for p in m["primitives"]]
    assert positions and sum(positions)>0
    expected=urllib.parse.parse_qs(urllib.parse.urlsplit(uri).query)["mesh_revision"][0]
    assert expected==hashlib.sha256(raw).hexdigest(),"tileset binding must match actual GLB hash"
    (output/"scene.glb").write_bytes(raw)
    report={"storage":storage,"revision":revision,"water_mvt_polygons":count,"glb_positions":sum(positions),"artifacts":{p.name:sha(p) for p in output.iterdir() if p.is_file()}}
    (output/"report.json").write_text(json.dumps(report,indent=2))
    print("Actual HTTP proof",json.dumps({k:v for k,v in report.items() if k!="artifacts"}))

def manifest(root,storage,expected):
    rev=(root/"active").read_text().strip();assert re.fullmatch(r"[a-f0-9]{16}",rev)
    path=root/rev;m=json.loads((path/"manifest.json").read_text())
    assert m["generation"]==rev and m["storage"]==storage and m["snapshot"]["sha256"]==expected
    # This fixture has two tagged points, one line, three full areas and
    # one unsupported mixed relation. New Osmium never invents relation geometry.
    assert m["format"]=="osm-storage-osmium-v2"
    assert m["feature_counts"]=={"point":2,"line":1,"polygon":3,"relation":0,"quarantine":0},m["feature_counts"]
    d=m["osm_export"]
    assert d["tool_version"]=="1.18.0" and d["export_geometry_errors"]==0 and d["source_relation_count"]==1
    assert d["represented_relation_ids"]==0 and d["relations_not_rendered"]==1
    assert d["exported_features"]==sum(d["render_rows"].values())+d["suppressed_alternate_representations"]
    assert d["suppressed_alternate_representations"]==3 and not d["quarantined_geometry"]
    for name,meta in m["diagnostic_artifacts"].items():
        diagnostic=(path/name).resolve();assert diagnostic.is_relative_to(path.resolve())
        assert diagnostic.stat().st_size==meta["bytes"] and sha(diagnostic)==meta["sha256"]
    assert any(p["cell"]==[0,0,0] for p in m["files"] if p["path"].startswith("polygon/") and p["rows"]>0), "cross-boundary full polygon must live at ancestor"
    for f in m["files"]:
        part=(path/"geoparquet"/f["path"]).resolve()
        assert part.is_relative_to(path.resolve())
        assert part.stat().st_size==f["bytes"] and sha(part)==f["sha256"]
    return path,m

def compare(geo,click,rows,expected):
    import pyarrow.parquet as pq
    a,ma=manifest(geo,"geoparquet",expected);b,mb=manifest(click,"clickhouse",expected)
    assert ma["feature_counts"]==mb["feature_counts"]
    def read(path,family):
        result={}
        for file in sorted((path/"geoparquet"/family).glob("*.parquet")):
            for row in pq.read_table(file).to_pylist():
                key=row["feature_id"];assert key not in result
                result[key]=(row["geometry_wkb"].hex(),row["properties_json"],tuple(row[k] for k in ("xmin","ymin","xmax","ymax")))
        return result
    for family in FAMILIES:
        expected_rows=read(a,family);backup=read(b,family)
        assert expected_rows==backup
        actual={}
        for line in (rows/(family+".jsonl")).read_text().splitlines():
            item=json.loads(line);key=item["feature_id"];assert key not in actual
            actual[key]=(item["geom"].lower(),item["properties_json"],tuple(item[k] for k in ("xmin","ymin","xmax","ymax")))
        assert actual==expected_rows,(family,len(actual),len(expected_rows))
        print(family,len(actual),"exact geometry, tags and bbox parity")

def offline(root,expected):
    import duckdb,os
    p,_=manifest(root,"geoparquet",expected)
    assert duckdb.__version__=="1.4.3"
    db=duckdb.connect(":memory:")
    db.execute("SET autoinstall_known_extensions=false");db.execute("SET autoload_known_extensions=false")
    extension=Path(os.environ["MAP_DUCKDB_SPATIAL_EXTENSION"]);assert extension.is_file()
    db.execute("LOAD '"+str(extension).replace("'","''")+"'")
    parts=[str(x) for x in (p/"geoparquet"/"polygon").glob("*.parquet")]
    desc=dict((r[0],r[1]) for r in db.execute("DESCRIBE SELECT * FROM read_parquet(?)",[parts]).fetchall())
    geom="geometry_wkb" if desc["geometry_wkb"].startswith("GEOMETRY") else "ST_GeomFromWKB(geometry_wkb)"
    count=db.execute("SELECT count(*) FROM read_parquet(?) WHERE ST_Intersects("+geom+", ST_MakeEnvelope(0,44.999767,.005493,45.003651))",[parts]).fetchone()[0]
    assert count>=3,("offline query excludes building/water unexpectedly",count)
    print("Actual signed extension and exact geometry query without network",count)

def main():
    p=argparse.ArgumentParser(description=__doc__);sub=p.add_subparsers(dest="cmd",required=True)
    a=sub.add_parser("fixture");a.add_argument("path",type=Path);a.add_argument("--incomplete",action="store_true")
    a=sub.add_parser("http");a.add_argument("base");a.add_argument("storage");a.add_argument("revision");a.add_argument("output",type=Path)
    a=sub.add_parser("manifest");a.add_argument("root",type=Path);a.add_argument("storage");a.add_argument("expected")
    a=sub.add_parser("compare");a.add_argument("geo",type=Path);a.add_argument("click",type=Path);a.add_argument("rows",type=Path);a.add_argument("expected")
    a=sub.add_parser("offline");a.add_argument("root",type=Path);a.add_argument("expected")
    a=p.parse_args()
    if a.cmd=="fixture":fixture(a.path,a.incomplete)
    elif a.cmd=="http":http(a.base,a.storage,a.revision,a.output)
    elif a.cmd=="manifest":manifest(a.root,a.storage,a.expected)
    elif a.cmd=="compare":compare(a.geo,a.click,a.rows,a.expected)
    else:offline(a.root,a.expected)
if __name__=="__main__":main()
