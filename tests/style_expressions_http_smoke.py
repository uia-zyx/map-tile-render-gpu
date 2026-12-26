"""Actual scoped feature-expression PNG regression, no external map data.

Usage: python tests/style_expressions_http_smoke.py target/debug/map-tile-render-gpu
Synthetic polygons, strokes and points are arranged in a real XYZ tile.
"""
import contextlib
import io
import json
import math
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from PIL import Image

BINARY=Path(sys.argv[1]).resolve()
O=20037508.342789244
Z=2
X=2
Y=2
PREFIX="/api/projects/expressions"


def request(base,path,method="GET",body=None):
    req=urllib.request.Request(base+path,method=method,
        data=json.dumps(body).encode() if body is not None else None,
        headers={"Content-Type":"application/json"})
    try:
        with urllib.request.urlopen(req,timeout=60) as result:
            return result.status,result.read()
    except urllib.error.HTTPError as error:
        return error.code,error.read()


def ok(base,path,method="GET",body=None):
    status,data=request(base,path,method,body)
    assert status==200,(path,status,data[:500])
    return data


@contextlib.contextmanager
def renderer(root):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    url=f"http://127.0.0.1:{port}"
    env={k:v for k,v in os.environ.items() if not k.startswith("MAP_") and "OPENAI" not in k}
    env.update(MAP_BIND=f"127.0.0.1:{port}",MAP_CONFIG=str(root/"config.json"),MAP_RENDERER="cpu",
               MAP_PROJECTS_DIR=str(root/"projects"),MAP_AI_ENABLE="0",MAP_MVT_ENABLE="1")
    logpath=root/"renderer.log"
    with logpath.open("wb") as log:
        proc=subprocess.Popen([str(BINARY)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(150):
                if proc.poll() is not None:raise AssertionError("renderer exited")
                try:
                    if request(url,"/healthz")[0]==200:break
                except OSError: pass
                time.sleep(.1)
            else:raise AssertionError("renderer readiness")
            yield url
        except BaseException:
            log.flush();print(logpath.read_text(errors="replace")[-6000:],file=sys.stderr)
            raise
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()


def ll(x,y):
    # Source coordinate specified in actual z2/x2/y2 tile-pixel units.
    n=256*(2**Z)
    return [(X*256+x)*360/n-180, math.degrees(math.atan(math.sinh(math.pi*(1-2*(Y*256+y)/n))))]


def feature(props,kind,coords):
    return {"type":"Feature","properties":props,"geometry":{"type":kind,"coordinates":coords}}


def polygon(props,left,right):
    return feature(props,"Polygon",[[ll(left,15),ll(right,15),ll(right,65),ll(left,65),ll(left,15)]])


def fixture(root):
    datasets={
      "areas":[polygon({"kind":"park"},10,60),polygon({"kind":"water"},72,122),
               polygon({"kind":None},134,184),polygon({},196,246)],
      "lines":[feature({"speed":"10"},"LineString",[ll(18,96),ll(238,96)]),
               feature({"speed":20},"LineString",[ll(18,126),ll(238,126)])],
      "marks":[
          feature({"kind":"a","score":8,"priority":1},"Point",ll(30,184)),
          feature({"kind":"b","score":10,"priority":9},"Point",ll(50,184)),
          feature({"kind":"a","score":10,"priority":100,"flag":"hide"},"Point",ll(120,184)),
          feature({"kind":"b","score":"5","priority":0},"Point",ll(132,184)),
          feature({"kind":None,"score":0},"Point",ll(190,184)),
          feature({},"Point",ll(220,184)),
          feature({"kind":"b","score":10},"Point",ll(265,184)), # outside tile, symbol enters its right edge
      ],
    }
    layers=[]
    for name,features in datasets.items():
        path=name+".geojson"
        (root/path).write_text(json.dumps({"type":"FeatureCollection","features":features}))
        layers.append({"id":name,"title":name,"kind":"geojson","path":path,"style":{"generalize":False}})
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","layers":layers}))


def rgba(png):
    img=Image.open(io.BytesIO(png)).convert("RGBA")
    assert img.size==(256,256)
    return img


def tile(base,layer,z=Z,x=X,y=Y):
    return rgba(ok(base,f"{PREFIX}/tiles/{layer}/{z}/{x}/{y}.png?renderer=cpu"))


def shared_path():
    return f"{PREFIX}/composite/{Z}/{X}/{Y}.png?"+urllib.parse.urlencode(
        dict(layers="areas,lines,marks",priorities="0,0,0",buffer=0,renderer="cpu"))


def wms_path():
    span=2*O/(2**Z)
    bbox=[-O+X*span,O-(Y+1)*span,-O+(X+1)*span,O-Y*span]
    return PREFIX+"/wms?"+urllib.parse.urlencode(dict(
        SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",
        BBOX=",".join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS="areas,lines,marks",STYLES="",
        FORMAT="image/png",TRANSPARENT="TRUE",DECLUTTER="shared",BUFFER=0,PRIORITIES="0,0,0",renderer="cpu"))


def same(a,b):
    assert all(x==y or (not x[3] and not y[3]) for x,y in zip(a.getdata(),b.getdata())), "native PNG mismatch"


def style():
    field=lambda f:{"kind":"field","field":f}
    return {
      "areas":{"fill":[0,0,0,0],"stroke":[0,0,0,0],"width":0,"point":[0,0,0,0],"radius":0,"generalize":False,
        "expressions":{
          "fill":{"op":"match","input":field("kind"),"branches":[
              {"key":"park","value":[1,0,0,1]},{"key":"water","value":[0,1,0,1]},
              {"key":None,"value":[1,1,0,1]}],"fallback":[0,0,1,1]},
          "opacity":{"op":"case","branches":[{"mode":"all","conditions":[{"input":field("kind"),"op":"eq","value":"water"}],"value":.5}],"fallback":1}}},
      "lines":{"fill":[0,0,0,0],"stroke":[0,0,0,0],"width":0,"point":[0,0,0,0],"radius":0,"generalize":False,
        "expressions":{
          "stroke":{"op":"case","branches":[{"mode":"all","conditions":[{"input":field("speed"),"op":"gte","value":15}],"value":[1,.5,0,1]}],"fallback":[1,0,1,1]},
          "width":{"op":"step","input":{"kind":"zoom"},"stops":[{"at":2,"value":6},{"at":3,"value":10}],"fallback":2}}},
      "marks":{"fill":[0,0,0,0],"stroke":[0,0,0,0],"width":0,"point":[0,0,0,0],"radius":0,"generalize":False,
        "point_outline":{"color":[1,1,1,1],"width":1},
        "point_declutter":{"priority_field":"priority","buffer_px":0,"min_zoom":3,"max_zoom":22},
        "expressions":{
          "point":{"op":"match","input":field("kind"),"branches":[
              {"key":"a","value":[1,0,0,1]},{"key":"b","value":[0,1,1,1]},
              {"key":None,"value":[1,1,0,1]}],"fallback":[0,1,0,1]},
          "radius":{"op":"interpolate","input":field("score"),"stops":[{"at":0,"value":4},{"at":10,"value":14}],"fallback":5},
          "opacity":{"op":"case","branches":[{"mode":"all","conditions":[{"input":field("flag"),"op":"eq","value":"hide"}],"value":0}],"fallback":1}}},
    }


def main(root):
    fixture(root)
    with renderer(root) as base:
        ok(base,PREFIX,"POST",{"title":"Expression fixture","clone_configured":True})
        draft=json.loads(ok(base,PREFIX))["active"]
        styles=style()
        for node in draft["nodes"]:node["style"]=styles[node["id"]]
        ok(base,PREFIX,"PUT",draft)
        layers={l["id"]:l for l in json.loads(ok(base,PREFIX+"/layers"))}
        assert all(not l["mvt_eligible"] for l in layers.values()),"expression layers must remain PNG"
        for name,value in styles.items():assert layers[name]["style"]["expressions"]==value["expressions"]

        areas=tile(base,"areas")
        assert areas.getpixel((35,40))==(255,0,0,255)
        water=areas.getpixel((96,40))
        assert water[:3]==(0,255,0) and 120<=water[3]<=136,water
        assert areas.getpixel((158,40))==(255,255,0,255), "actual null branch"
        assert areas.getpixel((220,40))==(0,0,255,255), "missing match uses fallback"

        lines=tile(base,"lines")
        assert lines.getpixel((100,96))==(255,0,255,255)
        assert lines.getpixel((100,126))[:3] in ((255,127,0),(255,128,0)), "numeric ordered comparison"
        assert lines.getpixel((100,100))[3]==0
        # Same geographic first line now at y192 in z3 child tile; zoom step widens it.
        next_lines=tile(base,"lines",3,4,4)
        assert next_lines.getpixel((100,196))[3]>200, "zoom expression must widen real line pixels"

        points=tile(base,"marks")
        assert points.getpixel((30,184))==(255,0,0,255)
        assert points.getpixel((50,184))==(0,255,255,255)
        assert points.getpixel((120,184))[3]==0, "opacity zero hides both point and outline"
        assert points.getpixel((132,184))==(0,255,255,255)
        assert points.getpixel((132,191))[3]>0 and points.getpixel((132,196))[3]==0, "numeric-string interpolate radius"
        assert points.getpixel((190,184))==(255,255,0,255)
        assert points.getpixel((220,184))==(0,255,0,255)
        assert points.getpixel((255,184))[3]>0, "outside point uses conservative expression radius padding"

        shared=ok(base,shared_path());comp=rgba(shared)
        assert comp.getpixel((30,184))[3]==0, "low-priority expression point must not leak into base pass"
        assert comp.getpixel((50,184))==(0,255,255,255)
        assert comp.getpixel((132,184))==(0,255,255,255), "invisible high-priority expression point must not block"
        assert comp.getpixel((255,184))[3]>0
        assert comp.getpixel((35,40))==(255,0,0,255)
        same(comp,rgba(ok(base,wms_path())))
        # Expanded viewport must preserve source zoom and draw a dynamic
        # point beyond the first native 256-pixel cell (not clip it at x=256).
        meta=PREFIX+f"/metatiles/{Z}/{X}/{Y}.png?"+urllib.parse.urlencode(dict(layers="areas,lines,marks",priorities="0,0,0",buffer=0,renderer="cpu",span=2))
        expanded=Image.open(io.BytesIO(ok(base,meta))).convert("RGBA")
        assert expanded.size==(512,512) and expanded.getpixel((265,184))==(0,255,255,255)
        crop=rgba(ok(base,meta+"&crop_x=0&crop_y=0"))
        same(crop,expanded.crop((0,0,256,256)))
        same(comp,crop)
        right=rgba(ok(base,meta+"&crop_x=1&crop_y=0"))
        same(right,expanded.crop((256,0,512,256)))
        assert right.getpixel((9,184))==(0,255,255,255)
        print("STYLE METATILE PASS: dynamic point beyond 256px viewport and exact native crop/composite parity")

        # Invalid typed expression or incompatible style must not replace the
        # previously validated project document.
        invalid=[
            {"radius":{"op":"literal","value":65}},
            {"fill":{"op":"eval","value":"arbitrary()"}},
            {"fill":{"op":"match","input":{"kind":"field","field":"a..b"},"branches":[{"key":1,"value":[1,0,0,1]}],"fallback":[0,0,0,0]}},
            {"opacity":{"op":"step","input":{"kind":"zoom"},"stops":[{"at":2,"value":.2},{"at":2,"value":.8}],"fallback":1}},
            {"width":{"op":"case","branches":[{"conditions":[{"input":{"kind":"zoom"},"op":"eq"}],"mode":"all","value":1}],"fallback":1}},
            {"radius":{"op":"match","input":{"kind":"zoom"},"branches":[{"key":1,"value":1},{"key":1.0,"value":2}],"fallback":4}},
            {"radius":{"op":"match","input":{"kind":"zoom"},"branches":[{"key":i,"value":i} for i in range(17)],"fallback":1}},
            {"opacity":{"op":"literal","value":-1}},
        ]
        for expr in invalid:
            broken=json.loads(json.dumps(draft));broken["nodes"][0]["style"]["expressions"]=expr
            status,data=request(base,PREFIX,"PUT",broken)
            assert status in (400,422),(expr,status,data[:400])
        for conflict in [
            {"casing":{"color":[1,1,1,1],"width":4}},
            {"feature_fill":{"field":"kind","categories":{"park":[1,0,0,1]}}},
            {"generalization":{"aggregate_buildings":True}},
        ]:
            broken=json.loads(json.dumps(draft));broken["nodes"][0]["style"].update(conflict)
            status,data=request(base,PREFIX,"PUT",broken)
            assert status in (400,422),(conflict,status,data[:400])
        assert ok(base,shared_path())==shared
    with renderer(root) as base:
        assert ok(base,shared_path())==shared, "style expression project persists after restart"
        same(rgba(shared),rgba(ok(base,wms_path())))
        def test(field,op,value):
            return {"kind":"condition","condition":{"input":{"kind":"field","field":field},"op":op,"value":value}}
        def rule(predicate,value,stop=True,min_zoom=0,max_zoom=22):
            return {"min_zoom":min_zoom,"max_zoom":max_zoom,"predicate":predicate,"stop":stop,"value":value}
        draft=json.loads(ok(base,PREFIX))["active"]
        areas_tree={"op":"rules","rules":[
            rule({"kind":"all","children":[test("kind","eq","park"),{"kind":"any","children":[test("kind","eq","park"),test("kind","eq","other")]}]},[1,0,1,1],False),
            rule({"kind":"all","children":[test("kind","eq","park"),{"kind":"not","child":test("kind","eq","water")}]},[1,0,0,1],max_zoom=2),
            rule(test("kind","eq","water"),[0,1,0,1]),
            rule(test("kind","eq",None),[1,1,0,1])],
            "fallback":[0,0,1,1]}
        radius_tree={"op":"rules","rules":[
            rule(test("score","gte",10),14),rule(test("score","gte",8),12),
            rule(test("score","gte",5),9),rule(test("score","eq",0),4)],"fallback":5}
        for node in draft["nodes"]:
            if node["id"]=="areas":node["style"]["expressions"]["fill"]=areas_tree
            if node["id"]=="marks":node["style"]["expressions"]["radius"]=radius_tree
        ok(base,PREFIX,"PUT",draft)
        # Exact same z2 paint from a different evaluator and shared point
        # radius/collision padding; different active rule selected at z3.
        tree_png=ok(base,shared_path());same(rgba(tree_png),rgba(shared))
        same(rgba(tree_png),rgba(ok(base,wms_path())))
        assert tile(base,"areas",3,4,4).getpixel((70,80))==(255,0,255,255)
        assert tile(base,"marks").getpixel((255,184))[3]>0
        layers={l["id"]:l for l in json.loads(ok(base,PREFIX+"/layers"))}
        assert layers["areas"]["style"]["expressions"]["fill"]==areas_tree
        bad=json.loads(json.dumps(draft));bad["nodes"][0]["style"]["expressions"]["fill"]["rules"][0]["min_zoom"]=23
        assert request(base,PREFIX,"PUT",bad)[0] in (400,422)
        assert ok(base,shared_path())==tree_png
    with renderer(root) as base:
        assert ok(base,shared_path())==tree_png, "rule tree persists"
        same(rgba(tree_png),rgba(ok(base,wms_path())))
    print("STYLE RULE TREE PASS: nested Boolean predicates, continue/stop, ELSE and zoom bounds, conservative radius/declutter, pixel parity and restart.")
    print("STYLE EXPRESSIONS HTTP PASS: real category/null/missing polygon fill + opacity, case numeric attributes, zoom step lines, interpolated point radii, hidden point/outline and shared collision/base suppression, tile-edge padding, persisted project, XYZ/WMS parity and invalid rejection.")


if __name__=="__main__":
    with tempfile.TemporaryDirectory(prefix="style-expressions-http-") as directory:
        main(Path(directory))
