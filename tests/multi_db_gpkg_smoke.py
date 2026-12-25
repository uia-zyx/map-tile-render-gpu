#!/usr/bin/env python3
"""Actual independent two-database PostGIS catalog + failed alias + GPKG render."""
import io,json,math,sys,subprocess,urllib.request,urllib.error,urllib.parse
from pathlib import Path
from PIL import Image
base=sys.argv[1].rstrip("/")
root=Path(sys.argv[2])
def call(path,method="GET",body=None,raw=None):
    data=raw if raw is not None else json.dumps(body).encode() if body is not None else None
    r=urllib.request.Request(base+path,data=data,method=method,headers={"Content-Type":"application/octet-stream" if raw is not None else "application/json"})
    try:
        with urllib.request.urlopen(r,timeout=60) as f:return f.status,f.read()
    except urllib.error.HTTPError as e:return e.code,e.read()
def ok(path,method="GET",body=None,raw=None):
    st,data=call(path,method,body,raw);assert st==200,(path,st,data[:500]);return data
def asjson(path,**kw):return json.loads(ok(path,**kw))
manifest=asjson("/api/catalog")
assert {x["id"] for x in manifest["sources"]}=={"alpha-db","beta-db","missing-db","offline-db"}
assert not any(secret in json.dumps(manifest) for secret in ("dsn_env","MAP_DATA_DSN","password=","host="))
def check(id):return asjson("/api/catalog/connections/"+id+"/status")
a,b,missing,offline=map(check,["alpha-db","beta-db","missing-db","offline-db"])
assert a["status"]=="partial" and a["query_mode"]=="read_only",a
assert {x["id"]:x["status"] for x in a["tables"]}=={"points":"ready","broken":"metadata_unavailable"},a
assert next(x for x in a["tables"] if x["id"]=="points")["srid"]==3857
assert b["status"]=="ready" and b["tables"]==[{"id":"points","status":"ready","srid":4326,"geometry_type":"POINT"}],b
assert missing["status"]=="not_configured" and offline["status"]=="unavailable",(missing,offline)
assert call("/api/catalog/connections/nonexistent/status")[0]==404
assert not any(secret in json.dumps([a,b,missing,offline]) for secret in ("dsn_env","MAP_DATA_DSN","password=","host=","127.0.0.1"))
# Metadata and typed preview independent, including same table alias in each DB.
for sid,srid in (("alpha-db",3857),("beta-db",4326)):
    m=asjson(f"/api/catalog/{sid}/points");assert m["srid"]==srid and m["geometry_type"]=="POINT"
    template=asjson(f"/api/catalog/{sid}/points/query-preview",method="POST",body={"columns":["name"],"filter":{"op":"gte","column":"rank","value":1},"limit":10})
    assert template["executed"] is False and "WHERE" in template["sql"] and "$1" in template["sql"]
print("Actual independent database connections: alpha (partial), beta (ready), missing and offline isolated",flush=True)
# Reproject actual selected GPKG vectors. Multi-layer container is retained only
# in diagnostic workspace, normalized project files alone are persisted.
def make_layer(name,geo,crs,append=False):
    path=root/"input.geojson";path.write_text(json.dumps({"type":"FeatureCollection","features":[{"type":"Feature","properties":{"name":name},"geometry":geo}]}))
    cmd=["ogr2ogr","-f","GPKG","-nln",name,"-t_srs",crs]
    if append:cmd+=["-update"]
    subprocess.run(cmd+[str(root/"multi.gpkg"),str(path)],check=True)
make_layer("parks 3857",{"type":"Polygon","coordinates":[[[-20,-20],[20,-20],[20,20],[-20,20],[-20,-20]]]},"EPSG:3857")
make_layer("Точки",{"type":"Point","coordinates":[0,60]},"EPSG:4326",True)
data=(root/"multi.gpkg").read_bytes()
for project in ("multi","separate","ui"):
    asjson("/api/projects/"+project,method="POST",body={"title":project,"clone_configured":False})
prefix="/api/projects/multi"
catalog=asjson(prefix+"/assets/inspect?name=multi.gpkg",method="POST",raw=data)
assert {x["name"] for x in catalog["layers"]}=={"parks 3857","Точки"}
asset=asjson(prefix+"/assets/import?"+urllib.parse.urlencode({"name":"multi.gpkg","layer":"parks 3857"}),method="POST",raw=data)
assert asset["path"].endswith(".geojson") and asset["metadata"]["imported_from"]["source_crs"]=="EPSG:3857"
draft={"title":"Two independent DBs and selected vector","sources":[
    {"kind":"catalog","id":"a","source_id":"alpha-db","table_id":"points"},
    {"kind":"catalog","id":"b","source_id":"beta-db","table_id":"points"},
    {"kind":"asset","id":"parks","path":asset["path"]}],
    "nodes":[
        {"kind":"layer","id":"parks","title":"Normalized vector","source_id":"parks","style":{"fill":[0,1,0,1]}},
        {"kind":"layer","id":"a","title":"Database alpha","source_id":"a","style":{"point":[1,0,0,1],"radius":5},"filter":{"op":"gte","column":"rank","value":1}},
        {"kind":"layer","id":"b","title":"Database beta","source_id":"b","style":{"point":[0,0,1,1],"radius":5}}]}
assert call("/api/projects/separate","PUT",draft)[0]==400
asjson(prefix,method="PUT",body=draft)
layers="parks,a,b"
q=urllib.parse.urlencode(dict(layers=layers,renderer="cpu",priorities="0,0,0",buffer=4))
tile=ok(prefix+"/composite/0/0/0.png?"+q)
img=Image.open(io.BytesIO(tile)).convert("RGBA")
assert img.getpixel((85,128))==(255,0,0,255) and img.getpixel((170,128))==(0,0,255,255) and img.getpixel((128,128))==(0,255,0,255)
R=20037508.342789244
wms=urllib.parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX=f"{-R},{-R},{R},{R}",WIDTH=256,HEIGHT=256,LAYERS=layers,STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",DECLUTTER="shared",BUFFER=4,PRIORITIES="0,0,0",renderer="cpu"))
other=Image.open(io.BytesIO(ok(prefix+"/wms?"+wms))).convert("RGBA")
assert all(x==y or (not x[3] and not y[3]) for x,y in zip(img.getdata(),other.getdata()))
img.save(root/"multi-db-gpkg-native.png")
assert asjson("/api/projects/separate/assets")["assets"]==[]
assert check("offline-db")["status"]=="unavailable" and asjson("/healthz")["status"]=="ok"
assert ok(prefix+"/composite/0/0/0.png?"+q)==tile
assert not any("gpkg"==p.suffix.lstrip(".") for p in (root/"projects"/"multi"/"assets").rglob("*"))
print("Actual two independent PostGIS layers + selected GPKG normalized vector, read-only SQL preview, project isolation, native single PNG XYZ/WMS exact RGBA: PASS",flush=True)
