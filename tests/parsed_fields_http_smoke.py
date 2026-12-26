"""Exact native rendered attribute coercion on GeoJSON, GPKG and real PostGIS."""
import copy,json,os,subprocess,tempfile,urllib.parse,sys
from pathlib import Path
from style_expressions_http_smoke import ok,request,ll,feature,rgba,same,O,Z,X,Y
from symbol_passes_http_smoke import renderer
OUT=Path(sys.argv[2]).resolve() if len(sys.argv)>2 else None

def parsed(field,format,json_path=None):
    return dict(kind="parsed_field",field=field,format=format,**({"json_path":json_path} if json_path else {}))

def style():
    return dict(generalize=False,point=[1,0,1,1],radius=5,
        feature_filter={"mode":"all","conditions":[{"input":parsed("enabled","boolean"),"op":"eq","value":True}]},
        expressions={"point":{"op":"match","input":parsed("score","number"),"branches":[
            {"key":8,"value":[1,0,0,1]},{"key":20,"value":[0,1,0,1]}],"fallback":[0,0,1,1]}},
        label={"field":"payload","field_format":"string","json_path":"detail.name","min_zoom":0,"max_zoom":22,"size":12,"placement":"point"})

def main(root):
    rows=[("a"," 8 ","YES",'{"detail":{"name":"Alpha"}}'),("b","20","true",'{"detail":{"name":"Beta"}}'),
          ("c","bad","1","invalid JSON"),("d","20","no",'{"detail":{"name":"Hidden"}}')]
    geo={"type":"FeatureCollection","features":[feature(dict(id=id,score=score,enabled=enabled,payload=payload),"Point",ll(x,100)) for x,(id,score,enabled,payload) in zip((35,95,155,215),rows)]}
    (root/"data.geojson").write_text(json.dumps(geo))
    subprocess.run(["ogr2ogr","-f","GPKG",str(root/"data.gpkg"),str(root/"data.geojson"),"-nln","features"],check=True)
    os.environ["FIELD_PARSER_FIXTURE_DSN"]=os.environ["MAP_TILE_TEST_POSTGIS_DSN"]
    ids=["file","package","database"]
    layers=[{"id":"file","title":"GeoJSON","kind":"geojson","path":"data.geojson","style":style()},
            {"id":"package","title":"GeoPackage","kind":"vector","path":"data.gpkg","style":style()},
            {"id":"database","title":"PostGIS","kind":"postgis","style":style()}]
    catalog={"sources":[{"id":"db","title":"Fixture","dsn_env":"FIELD_PARSER_FIXTURE_DSN","tables":[{"id":"fields","schema":"map_tile_test","table":"parsed_features","geometry_column":"geom"}]}],
      "trees":[{"source_id":"db","table_id":"fields","nodes":[{"kind":"layer","layer_id":"database"}]}]}
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","view":{"lon":ll(128,128)[0],"lat":ll(128,128)[1],"zoom":2},"layers":layers,"catalog":catalog}))
    p="/api/projects/parsed-fields"
    def tile(base,layer):return rgba(ok(base,f"{p}/tiles/{layer}/{Z}/{X}/{Y}.png?renderer=cpu"))
    with renderer(root) as base:
        ok(base,p,"POST",{"title":"Parsed fields","clone_configured":True})
        data=json.loads(ok(base,p+"/layers"))
        assert all(l["style"]["feature_filter"]==style()["feature_filter"] for l in data)
        assert any(l["id"]=="file" and "score" in {f["name"] for f in l["field_hints"]} for l in data)
        images=[]
        for layer in ids:
            im=tile(base,layer);images.append(im)
            for x,color in [(35,(255,0,0,255)),(95,(0,255,0,255)),(155,(0,0,255,255))]:
                assert im.getpixel((x,100))==color,(layer,x,im.getpixel((x,100)))
            assert im.crop((195,70,250,135)).getbbox() is None,(layer,"filtered label or geometry")
            assert im.crop((10,70,60,93)).getbbox() is not None or im.crop((10,107,60,132)).getbbox() is not None,(layer,"parsed label missing")
            assert im.crop((135,70,175,93)).getbbox() is None and im.crop((135,107,175,132)).getbbox() is None,(layer,"invalid JSON label must remain absent")
        same(images[0],images[1]);same(images[0],images[2])
        # Native same WMS and XYZ bytes/pixels.
        span=2*O/2**Z;bbox=[-O+X*span,O-(Y+1)*span,-O+(X+1)*span,O-Y*span]
        q=dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX=",".join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS="database",STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",renderer="cpu")
        same(images[2],rgba(ok(base,p+"/wms?"+urllib.parse.urlencode(q))))
        draft=json.loads(ok(base,p))["active"]
        broken=copy.deepcopy(draft)
        broken["nodes"][0]["style"]["feature_filter"]={"mode":"all","conditions":[]}
        assert request(base,p,"PUT",broken)[0] in (400,422)
        same(images[0],tile(base,"file"))
        if OUT:
            OUT.mkdir(parents=True,exist_ok=True)
            images[0].save(OUT/"parsed-field-native.png")
            ok(base,"/api/projects/parsed-browser","POST",{"title":"Parsed browser","clone_configured":True})
            subprocess.run(["node",str(Path(__file__).with_name("parsed_fields_browser_smoke.mjs")),base,str(OUT)],check=True,timeout=160)
    with renderer(root) as base:
        same(images[0],tile(base,"file"))
    print("PARSED FIELDS PASS: real native GeoJSON/GPKG/PostGIS identical RGB + parsed labels, invalid JSON null, hidden geometry+labels, saved scope/restart, invalid filter rejection, WMS parity")

if __name__=="__main__":
    with tempfile.TemporaryDirectory(prefix="parsed-fields-") as d:main(Path(d))
