#!/usr/bin/env python3
"""Actual file -> restricted PostGIS import -> saved project -> Tegola PBF/PNG."""
import gzip, io, json, os, pathlib, struct, subprocess, sys, urllib.error, urllib.parse, urllib.request, zipfile

def fixture(root):
    from osgeo import ogr,osr
    ogr.UseExceptions()
    root.mkdir(exist_ok=True,parents=True)
    ref=osr.SpatialReference();ref.ImportFromEPSG(3857)
    o=20037508.342789244;w=2*o/2**14;u=-o+5000*w;v=o-5000*w
    def xy(x,y):return (u+x*w/256,v-y*w/256)
    def pt(x,y):return "POINT (%f %f)"%xy(x,y)
    def rect(x0,y0,x1,y1):
        p=[xy(x0,y0),xy(x1,y0),xy(x1,y1),xy(x0,y1),xy(x0,y0)]
        return "POLYGON (("+",".join("%f %f"%a for a in p)+"))"
    def line(x0,y0,x1,y1):return "LINESTRING ("+",".join("%f %f"%a for a in (xy(x0,y0),xy(x1,y1)))+")"
    def write(driver, path, layer_name, kind, rows, boolean):
        ds=ogr.GetDriverByName(driver).CreateDataSource(str(path));assert ds
        opts=["ENCODING=UTF-8"] if driver=="ESRI Shapefile" else []
        layer=ds.CreateLayer(layer_name,ref,kind,options=opts)
        for name,typ,sub in (("name",ogr.OFTString,None),("rank",ogr.OFTInteger,None),("active",ogr.OFTInteger,ogr.OFSTBoolean if boolean else None)):
            field=ogr.FieldDefn(name,typ)
            if sub is not None:field.SetSubType(sub)
            assert layer.CreateField(field)==0
        for name,rank,active,wkt in rows:
            f=ogr.Feature(layer.GetLayerDefn())
            if name is None:f.SetFieldNull("name")
            else:f.SetField("name",name)
            f.SetField("rank",rank);f.SetField("active",int(active));f.SetGeometry(ogr.CreateGeometryFromWkt(wkt))
            assert layer.CreateFeature(f)==0
        ds=None
    shp=root/"shapes";shp.mkdir()
    write("ESRI Shapefile",shp/"parks.shp","parks",ogr.wkbPolygon,[("Парк",0,True,rect(20,20,60,60)),(None,2,True,rect(180,40,210,70))],False)
    write("GeoPackage" if ogr.GetDriverByName("GeoPackage") else "GPKG",root/"sites.gpkg","sites",ogr.wkbPoint,[("Точка",0,False,pt(80,80)),("Unused",3,True,pt(150,90)),(None,0,False,pt(100,80))],True)
    write("FlatGeobuf",root/"rivers.fgb","rivers",ogr.wkbLineString,[("Река",0,False,line(100,180,100,220))],True)
    with zipfile.ZipFile(root/"survey.zip","w",compression=zipfile.ZIP_DEFLATED) as z:
        for path in shp.iterdir():z.write(path,path.name)
    print("REAL NON-OSM FIXTURE: Shapefile polygon, GPKG points, FlatGeobuf line, typed Unicode/null/zero/false",flush=True)


def varint(raw,i):
    v=0
    for shift in range(0,70,7):
        assert i<len(raw)
        b=raw[i];i+=1;v|=(b&127)<<shift
        if not b&128:return v,i
    raise AssertionError("invalid varint")

def parse(raw):
    out={};i=0
    while i<len(raw):
        key,i=varint(raw,i);n,wire=key>>3,key&7
        if wire==0:value,i=varint(raw,i)
        elif wire==2:
            size,i=varint(raw,i);value=raw[i:i+size];assert len(value)==size;i+=size
        elif wire in (1,5):
            size=8 if wire==1 else 4;value=raw[i:i+size];assert len(value)==size;i+=size
        else:raise AssertionError(("wire",wire))
        out.setdefault(n,[]).append(value)
    return out

def value(raw):
    d=parse(raw);assert len(d)==1
    n,arr=next(iter(d.items()));v=arr[0]
    if n==1:return v.decode()
    if n==2:return struct.unpack("<f",v)[0]
    if n==3:return struct.unpack("<d",v)[0]
    if n in (4,5):return v
    if n==6:return (v>>1)^-(v&1)
    if n==7:return bool(v)
    raise AssertionError(("value",n))

def mvt(raw):
    if raw[:2]==b"\x1f\x8b":raw=gzip.decompress(raw)
    result={}
    for layer in parse(raw).get(3,[]):
        d=parse(layer);name=d[1][0].decode()
        keys=[v.decode() for v in d.get(3,[])];values=[value(v) for v in d.get(4,[])]
        features=[]
        for f in d.get(2,[]):
            feature=parse(f);tags=feature.get(2,[b""])[0];indices=[];i=0
            while i<len(tags):v,i=varint(tags,i);indices.append(v)
            assert len(indices)%2==0
            props={keys[indices[k]]:values[indices[k+1]] for k in range(0,len(indices),2)}
            assert feature.get(4),"feature geometry absent"
            features.append(props)
        result[name]=features
    return result


def proof(base,root,container):
    from PIL import Image
    bundle=json.loads((root/"result.json").read_text())
    manifest=bundle["source_manifest"];draft=bundle["project"]["draft"];project=bundle["project"]["id"]
    prefix="/api/projects/"+project
    def call(path,method="GET",body=None):
        req=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={"Content-Type":"application/json"})
        try:r=urllib.request.urlopen(req,timeout=60)
        except urllib.error.HTTPError as error:r=error
        with r:return r.status,r.read()
    def ok(path,method="GET",body=None):
        st,data=call(path,method,body);assert st==200,(path,st,data[:700]);return data
    def js(path,method="GET",body=None):return json.loads(ok(path,method,body))
    def sql(q):
        return subprocess.check_output(["docker","exec",container,"psql","-XqAt","-v","ON_ERROR_STOP=1","-U","postgres","-d","map_files","-c",q],text=True).strip()
    def count():
        return int(sql("SELECT coalesce(sum(calls),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query ILIKE '%ST_AsMVT(%'"))
    names={m["name"]:m for m in manifest["layers"]}
    assert set(names)=={"parks","sites","rivers"},names.keys()
    for name,m in names.items():
        t=m["table"];schema="rms_vector_import"
        assert sql(f"SELECT count(*) FROM {schema}.{t}")==str(m["rows"])
        assert sql(f"SELECT bool_and(ST_SRID(geom)=3857) FROM {schema}.{t}")== "t"
        assert sql(f"SELECT pg_catalog.has_table_privilege('map_reader','{schema}.{t}','SELECT'),pg_catalog.has_table_privilege('map_reader','{schema}.{t}','INSERT')")=="t|f"
        assert sql(f"SELECT count(*) FROM pg_indexes WHERE schemaname='{schema}' AND tablename='{t}' AND indexdef ILIKE '%USING gist%'")=="1"
    assert sql(f"SELECT count(*) FROM rms_vector_import.{names['sites']['table']} WHERE active=false AND rank=0 AND name IS NULL")=="1"
    assert sql(f"SELECT count(*) FROM rms_vector_import.{names['sites']['table']} WHERE active=false AND rank=0 AND name='Точка'")=="1"
    catalog=js("/api/catalog")
    assert len(catalog["sources"])==1 and len(catalog["sources"][0]["tables"])==3,catalog
    alias=catalog["sources"][0]["id"]
    for m in names.values():
        md=js(f"/api/catalog/{alias}/{m['id']}")
        assert md["srid"]==3857 and md["geometry_type"].lower()==m["table_geometry_type"].lower()
        assert {c["name"] for c in md["columns"]}>={"name","rank","active","geom"}
    md=js(f"/api/catalog/{alias}/{names['sites']['id']}")
    by={f["name"]:f for f in md["columns"]}
    assert by["rank"]["kind"]=="integer" and by["active"]["kind"]=="boolean" and by["name"]["nullable"] is True
    field_path=f"/api/catalog/{alias}/{names['sites']['id']}/field-sample"
    for column,expected in [("active",{"true","false"}),("rank",{"0","3"}),("name",{"Точка","Unused",None})]:
        samples=js(field_path,"POST",{"column":column})
        assert samples["executed"] is True and samples["sample_only"] is True and {r[0] for r in samples["rows"]}==expected,samples
    assert call(field_path,"POST",{"column":"geom"})[0]==400
    assert call(field_path,"POST",{"column":"rank;SELECT"} )[0]==400
    preview=js(f"/api/catalog/{alias}/{names['sites']['id']}/query-preview","POST",{"columns":["name","rank","active"],"filter":{"op":"eq","column":"active","value":False},"limit":10})
    assert preview["executed"] is False and "WHERE" in preview["sql"]
    js(prefix,"POST",{"title":"Actual imported file project","clone_configured":False})
    ids={m["id"]:n for n,m in names.items()}
    for node in draft["nodes"]:
        name=ids[node["id"]]
        node["filter"]={"op":"eq","column":"active","value":False} if name!="parks" else {"op":"gte","column":"rank","value":0}
        node["style"]={"generalize":False,"fill":[0,1,0,1] if name=="parks" else [0,0,0,0],
                       "stroke":[0,0,1,1] if name=="rivers" else [0,0,0,0],
                       "width":3 if name=="rivers" else 0,"point":[1,0,0,1] if name=="sites" else [0,0,0,0],
                       "radius":5 if name=="sites" else 0}
    saved=js(prefix,"PUT",draft);rev=saved["revision"]
    req={"revision":rev,"cache_maxzoom":14}
    plan=js(prefix+"/tegola/plan","POST",req)
    assert plan["compile_ready"] and plan["postgis_leaves"]==3 and plan["maplibre_style_compatible"],plan
    prepared=js(prefix+"/tegola/prepare","POST",req);m=prepared["map"]
    before=count()
    activation=js(prefix+"/tegola/activate","POST",dict(req,probe=[14,5000,5000],allow_quantized_preview=True))
    assert activation["active"] and activation["map"]==m and count()==before+1,activation
    after=count()
    def pbf(rev,m):return ok(prefix+"/tegola/tiles/14/5000/5000.pbf?"+urllib.parse.urlencode({"map":m,"rev":rev}))
    def tile():return ok(prefix+"/composite/14/5000/5000.png?"+urllib.parse.urlencode({"layers":",".join(n["id"] for n in draft["nodes"]),"renderer":"cpu","priorities":"0,0,0","buffer":4}))
    raw=pbf(rev,m);style=js(prefix+"/tegola/style.json?"+urllib.parse.urlencode({"map":m,"rev":rev}))
    decoded=mvt(raw);f= [p for features in decoded.values() for p in features]
    # The standard MVT Value schema omits nulls rather than encoding a
    # nonexistent null scalar. False and zero must remain distinct typed values.
    assert any(p.get("name")=="Точка" and p.get("active") is False and type(p.get("rank")) is int and p["rank"]==0 for p in f),f
    assert any("name" not in p and p.get("active") is False and p.get("rank")==0 for p in f),f
    assert any(p.get("name")=="Река" and p.get("active") is False and p.get("rank")==0 for p in f),f
    assert not any(p.get("name")=="Unused" for p in f),f
    assert {layer["source-layer"] for layer in style["layers"] if "source-layer" in layer} <= set(decoded),style
    print("IMPORTED_FILE_PBF_TYPED_PASS",ids,"native fidelity",plan.get("native_fidelity_issues",[]),flush=True)
    png=tile();img=Image.open(io.BytesIO(png)).convert("RGBA")
    assert img.getpixel((40,40))==(0,255,0,255) and img.getpixel((80,80))==(255,0,0,255) and img.getpixel((100,200))==(0,0,255,255)
    assert count()==after and tile()==png and pbf(rev,m)==raw
    (root/"imported-native-map.png").write_bytes(png)
    # Paint-only update keeps the same source generation and no SQL.
    point_node=next(n for n in draft["nodes"] if ids[n["id"]]=="sites")
    point_node["style"]["point"]=[1,0,1,1]
    rev2=js(prefix,"PUT",draft)["revision"];req2={"revision":rev2,"cache_maxzoom":14}
    assert js(prefix+"/tegola/prepare","POST",req2)["map"]==m
    assert js(prefix+"/tegola/activate","POST",dict(req2,probe=[14,5000,5000],allow_quantized_preview=True))["active"]
    assert count()==after and pbf(rev2,m)==raw
    assert Image.open(io.BytesIO(tile())).convert("RGBA").getpixel((80,80))==(255,0,255,255)
    # Changed source filter generates a distinct configured data cache.
    point_node["filter"]={"op":"eq","column":"active","value":True}
    rev3=js(prefix,"PUT",draft)["revision"];req3={"revision":rev3,"cache_maxzoom":14}
    m3=js(prefix+"/tegola/prepare","POST",req3)["map"];assert m3!=m
    assert js(prefix+"/tegola/activate","POST",dict(req3,probe=[14,5000,5000],allow_quantized_preview=True))["active"]
    assert count()==after+1
    assert any(p.get("name")=="Unused" for g in mvt(pbf(rev3,m3)).values() for p in g)
    print("ACTUAL_FILES_POSTGIS_TEGOLA_PASS imported Shapefile/GPKG/FGB, restricted typed catalog, standard PBF+native PNG, paint reuse SQL0, filter generation invalidation")

if __name__=="__main__":
    if sys.argv[1]=="fixture":fixture(pathlib.Path(sys.argv[2]))
    else:proof(sys.argv[1],pathlib.Path(sys.argv[2]),sys.argv[3])
