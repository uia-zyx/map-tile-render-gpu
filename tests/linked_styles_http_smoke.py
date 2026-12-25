"""Actual project-local linked vector styles and shared palette contract.
Run: python tests/linked_styles_http_smoke.py target/debug/map-tile-render-gpu
No network or external geodata; the synthetic 2-layer map is isolated.
"""
import contextlib
import copy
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
Z,X,Y=2,2,2
A="/api/projects/linked"
B="/api/projects/other"


def call(base,path,method="GET",body=None,raw=None,content_type="application/json"):
    req=urllib.request.Request(base+path,method=method,
        data=raw if raw is not None else json.dumps(body).encode() if body is not None else None,
        headers={"Content-Type":content_type})
    try:
        with urllib.request.urlopen(req,timeout=100) as response:
            return response.status,response.headers,response.read()
    except urllib.error.HTTPError as error:
        return error.code,error.headers,error.read()


def ok(base,path,method="GET",body=None,raw=None,content_type="application/json"):
    status,headers,data=call(base,path,method,body,raw,content_type)
    assert status==200,(path,status,data[:500])
    return headers,data


def doc(base,prefix=A):
    return json.loads(ok(base,prefix)[1])["active"]


@contextlib.contextmanager
def renderer(root):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    url=f"http://127.0.0.1:{port}"
    env={k:v for k,v in os.environ.items() if not k.startswith("MAP_") and "OPENAI" not in k}
    env.update(MAP_BIND=f"127.0.0.1:{port}",MAP_CONFIG=str(root/"config.json"),
               MAP_RENDERER="cpu",MAP_PROJECTS_DIR=str(root/"projects"),MAP_AI_ENABLE="0")
    logpath=root/"renderer.log"
    with logpath.open("wb") as log:
        proc=subprocess.Popen([str(BINARY)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(150):
                if proc.poll() is not None:raise AssertionError("renderer exited")
                try:
                    if call(url,"/healthz")[0]==200:break
                except OSError:pass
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
    n=256*(2**Z)
    return [(X*256+x)*360/n-180, math.degrees(math.atan(math.sinh(math.pi*(1-2*(Y*256+y)/n))))]


def fixture(root):
    layers=[]
    for name,left,right in [("west",20,90),("east",140,210)]:
        row={"type":"Feature","properties":{"name":name},"geometry":{"type":"Polygon",
             "coordinates":[[ll(left,40),ll(right,40),ll(right,110),ll(left,110),ll(left,40)]]}}
        (root/(name+".geojson")).write_text(json.dumps({"type":"FeatureCollection","features":[row]}))
        layers.append({"id":name,"title":name,"kind":"geojson","path":name+".geojson",
                       "style":{"generalize":False}})
    image=root/"image.tif"
    subprocess.run(["gdal_create","-of","GTiff","-ot","Byte","-outsize","8","8","-burn","90",
                    "-a_srs","EPSG:4326","-a_ullr","-1","1","1","-1",str(image)],check=True)
    layers.append({"id":"image","title":"Raster","kind":"raster","path":"image.tif"})
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","layers":layers}))


def basic(color):
    return {"fill":color,"stroke":[0,0,0,0],"width":0,"point":[0,0,0,0],"radius":0,"generalize":False}

def image(raw,size=256):
    result=Image.open(io.BytesIO(raw)).convert("RGBA")
    assert result.size==(size,size),result.size
    return result


def same(a,b):
    assert a.size==b.size
    assert all(x==y or (not x[3] and not y[3]) for x,y in zip(a.getdata(),b.getdata())), "native PNG mismatch"


def composite(prefix=A):
    return f"{prefix}/composite/{Z}/{X}/{Y}.png?"+urllib.parse.urlencode(
        dict(layers="west,east",priorities="0,0",buffer=4,renderer="cpu"))


def wms(prefix=A):
    span=2*O/(2**Z)
    bbox=[-O+X*span,O-(Y+1)*span,-O+(X+1)*span,O-Y*span]
    return prefix+"/wms?"+urllib.parse.urlencode(dict(
        SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",
        BBOX=",".join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS="west,east",STYLES="",
        FORMAT="image/png",TRANSPARENT="TRUE",DECLUTTER="shared",BUFFER=4,PRIORITIES="0,0",renderer="cpu"))


def meta(prefix=A,crop=False):
    params=dict(layers="west,east",priorities="0,0",buffer=4,renderer="cpu",span=2)
    if crop:params.update(crop_x=0,crop_y=0)
    return f"{prefix}/metatiles/{Z}/{X}/{Y}.png?"+urllib.parse.urlencode(params)


def verify_render(base,prefix,west,east):
    legends={row["id"]:row for row in json.loads(ok(base,prefix+"/legend")[1])}
    for layer,color in [("west",west),("east",east)]:
        assert tuple(round(c*255) for c in legends[layer]["style"]["fill"])==color, "server legend effective style mismatch"
    raw=ok(base,composite(prefix))[1]
    result=image(raw)
    assert result.getpixel((55,75))==west,result.getpixel((55,75))
    assert result.getpixel((175,75))==east,result.getpixel((175,75))
    for layer,x,color in [("west",55,west),("east",175,east)]:
        actual=image(ok(base,f"{prefix}/tiles/{layer}/{Z}/{X}/{Y}.png?renderer=cpu")[1])
        assert actual.getpixel((x,75))==color
    same(result,image(ok(base,wms(prefix))[1]))
    full=image(ok(base,meta(prefix))[1],512)
    crop=image(ok(base,meta(prefix,True))[1])
    same(result,full.crop((0,0,256,256)))
    same(result,crop)
    return raw


def reject(base,draft,prefix=A):
    status,_,data=call(base,prefix,"PUT",draft)
    assert status in (400,422),(status,data[:500])


def main(root):
    fixture(root)
    red=(255,0,0,255);blue=(0,0,255,255);green=(0,255,0,255)
    with renderer(root) as base:
        health=json.loads(ok(base,"/healthz")[1])
        assert health["style_features"]["linked_styles"] and health["style_features"]["project_palettes"]
        for prefix in (A,B):
            ok(base,prefix,"POST",{"title":prefix.rsplit("/",1)[1],"clone_configured":True})
        draft=doc(base)
        assert "style_library" not in draft and "palettes" not in draft, "ordinary legacy document unchanged"
        common=basic([1,0,0,1])
        draft["style_library"]=[{"id":"common","title":"Shared appearance","style":common}]
        draft["palettes"]=[{"id":"colors","title":"Project swatches","colors":[[1,0,0,1],[0,0,1,1]]}]
        # Canonical typed Style equality tolerates omitted defaults/raw key ordering.
        for node in draft["nodes"][:2]:
            node["style_ref"]="common";node["style"]=copy.deepcopy(common)
        ok(base,A,"PUT",draft)
        saved=doc(base)
        definition=saved["style_library"][0]["style"]
        assert all(node["style"]==definition and node["style_ref"]=="common" for node in saved["nodes"][:2])
        assert saved["palettes"]==draft["palettes"]
        before=verify_render(base,A,red,red)
        old_meta=ok(base,meta(A))[1]

        # A stale, ordinary per-layer style edit cannot affect the shared
        # definition or other layers. Changing only a definition is also rejected.
        stale=copy.deepcopy(saved);stale["nodes"][0]["style"]["fill"]=[0,0,1,1]
        reject(base,stale)
        stale=copy.deepcopy(saved);stale["style_library"][0]["style"]["fill"]=[0,0,1,1]
        reject(base,stale)
        stale=copy.deepcopy(saved);stale["style_library"]=[]
        reject(base,stale)
        stale=copy.deepcopy(saved);stale["nodes"][0]["style_ref"]="missing"
        reject(base,stale)
        # Raster style is not geometry appearance; do not pretend its pixels
        # follow this vector-only style library.
        wrong=copy.deepcopy(saved);wrong["nodes"][2]["style_ref"]="common";wrong["nodes"][2]["style"]=copy.deepcopy(definition)
        reject(base,wrong)
        assert doc(base)==saved and ok(base,composite())[1]==before

        # A complete atomically updated library and both snapshots change actual
        # XYZ, shared WMS and already-warmed metatile output together.
        update=copy.deepcopy(saved);update["style_library"][0]["style"]["fill"]=[0,0,1,1]
        for node in update["nodes"][:2]:node["style"]=copy.deepcopy(update["style_library"][0]["style"])
        ok(base,A,"PUT",update)
        updated=doc(base)
        after=verify_render(base,A,blue,blue)
        assert after!=before and ok(base,meta(A))[1]!=old_meta
        # Palette-only edit updates swatches but does not mutate rendered styles.
        palette=copy.deepcopy(updated);palette["palettes"][0]["colors"]=[[0,1,0,1]]
        ok(base,A,"PUT",palette);updated=doc(base)
        assert ok(base,composite())[1]==after and updated["palettes"][0]["colors"]==[[0,1,0,1]]

        # Explicit unlink retains a detached copy; a subsequent library edit
        # affects only the remaining linked layer.
        unlinked=copy.deepcopy(updated)
        del unlinked["nodes"][0]["style_ref"]
        unlinked["style_library"][0]["style"]["fill"]=[0,1,0,1]
        unlinked["nodes"][1]["style"]=copy.deepcopy(unlinked["style_library"][0]["style"])
        ok(base,A,"PUT",unlinked)
        saved=doc(base)
        independent=verify_render(base,A,blue,green)
        assert "style_ref" not in saved["nodes"][0] and saved["nodes"][1]["style_ref"]=="common"

        # Independent project may reuse the same local ID without inheriting A.
        other=doc(base,B);other["style_library"]=[{"id":"common","title":"Independent style","style":basic([1,0,0,1])}]
        for node in other["nodes"][:2]:
            node["style_ref"]="common";node["style"]=copy.deepcopy(other["style_library"][0]["style"])
        ok(base,B,"PUT",other);other=doc(base,B)
        verify_render(base,B,red,red)
        assert "palettes" not in other and ok(base,composite())[1]==independent

        # All definitions validate in the selected project's existing asset
        # store, even unreferenced library entries, never the global store.
        svg=b'<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="#404040"/></svg>'
        asset=json.loads(ok(base,A+"/patterns","POST",raw=svg,content_type="image/svg+xml")[1])["asset_id"]
        with_pattern=copy.deepcopy(saved);pattern=basic([1,1,1,1]);pattern["pattern"]={"asset_id":asset,"size":8,"gap":1,"angle":0,"opacity":1}
        pattern_entry={"id":"project-symbol","title":"Local pattern","style":pattern}
        with_pattern["style_library"].append(pattern_entry)
        ok(base,A,"PUT",with_pattern);saved=doc(base)
        # Unlinked style library definition still may not mention a foreign asset.
        wrong=copy.deepcopy(other);wrong["style_library"].append(pattern_entry)
        reject(base,wrong,B);assert doc(base,B)==other
        wrong=copy.deepcopy(saved);wrong["style_library"][-1]["style"]["pattern"]["asset_id"]="0"*64
        reject(base,wrong)
        # Layer-specific masks are not portable style definitions.
        mask=copy.deepcopy(saved);mask["style_library"].append({"id":"invalid-mask","title":"Mask",
            "style":dict(basic([1,1,0,1]),spatial_mask={"sources":[{"layer_id":"west","operation":"include"}],"inside_fill":[1,1,1,1]})})
        reject(base,mask)
        # Duplicate IDs, invalid ID/title/ranges/limits.
        broken=[]
        def changed(fn):
            d=copy.deepcopy(saved);fn(d);broken.append(d)
        changed(lambda d:d["style_library"].append(copy.deepcopy(d["style_library"][0])))
        changed(lambda d:d["palettes"].append(copy.deepcopy(d["palettes"][0])))
        changed(lambda d:d["style_library"].append({"id":"../x","title":"Invalid","style":basic([1,0,0,1])}))
        changed(lambda d:d["style_library"].append({"id":"empty","title":"   ","style":basic([1,0,0,1])}))
        changed(lambda d:d["palettes"][0].update(colors=[[1.1,0,0,1]]))
        changed(lambda d:d["palettes"][0].update(colors=[]))
        changed(lambda d:d["palettes"][0].update(colors=[[0,0,0,1]]*33))
        changed(lambda d:d.update(palettes=[{"id":f"p{i}","title":"Palette","colors":[[0,0,0,1]]} for i in range(33)]))
        changed(lambda d:d.update(style_library=[{"id":f"s{i}","title":"Style","style":basic([1,0,0,1])} for i in range(65)]))
        for d in broken:reject(base,d)
        assert doc(base)==saved

        # Draft storage must also reject stale/foreign references and never
        # alter the active project. Canonical valid drafts remain editable.
        ok(base,A+"/draft","PUT",saved)
        legacy=json.loads(ok(base,A+"/draft")[1])
        assert legacy["applied"] is False and legacy["draft"]==saved
        stale=copy.deepcopy(saved);stale["nodes"][1]["style"]["fill"]=[1,0,0,1]
        assert call(base,A+"/draft","PUT",stale)[0]==400
        assert call(base,B+"/draft","PUT",dict(other,style_library=other["style_library"]+[pattern_entry]))[0]==400
        assert doc(base)==saved and ok(base,composite())[1]==independent

        # Definition deletion requires all references to be detached.
        final=copy.deepcopy(saved);del final["nodes"][1]["style_ref"]
        final["style_library"]=[entry for entry in final["style_library"] if entry["id"]!="common"]
        ok(base,A,"PUT",final)
        final=doc(base)
        assert all("style_ref" not in node for node in final["nodes"])
        assert [e["id"] for e in final["style_library"]]==["project-symbol"]
        assert ok(base,composite())[1]==independent
    with renderer(root) as base:
        assert doc(base)==final and doc(base,B)==other
        assert ok(base,composite())[1]==independent
        verify_render(base,A,blue,green);verify_render(base,B,red,red)
        assert json.loads(ok(base,A+"/draft")[1])["draft"]==saved
    print("LINKED STYLES HTTP PASS: exact materialized snapshots, atomic shared edits, unlink and deletion protection, palette isolation, scoped asset/mask/raster guards, actual XYZ/WMS/metatile pixels and cache invalidation, drafts and restart.")


if __name__=="__main__":
    with tempfile.TemporaryDirectory(prefix="linked-styles-http-") as directory:
        main(Path(directory))
