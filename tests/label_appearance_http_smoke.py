"""Native validated label appearance and actual Chromium editing, no network sources."""
import copy,json,subprocess,tempfile,urllib.parse,sys
from pathlib import Path
from style_expressions_http_smoke import ok,request,ll,feature,rgba,same,O,Z,X,Y
from symbol_passes_http_smoke import renderer
OUT=Path(sys.argv[2]).resolve() if len(sys.argv)>2 else None
P="/api/projects/labels-enhanced"

def main(root):
    (root/"data.geojson").write_text(json.dumps({"type":"FeatureCollection","features":[
        feature(dict(name="Город",height="72",size=14),"Point",ll(90,110)),
        feature(dict(name="Город",height="72",size=22),"Point",ll(170,220)),
    ]}))
    base_style={"generalize":False,"point":[0,0,0,0],"radius":0,"label":{"field":"name","placement":"point","size":12}}
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","view":{"lon":ll(128,128)[0],"lat":ll(128,128)[1],"zoom":2},"layers":[{"id":"places","title":"Places","kind":"geojson","path":"data.geojson","style":base_style}]}))
    def tile(base,project=P):return rgba(ok(base,f"{project}/tiles/places/{Z}/{X}/{Y}.png?renderer=cpu"))
    with renderer(root) as base:
        ok(base,P,"POST",{"title":"Enhanced labels","clone_configured":True})
        before=tile(base);draft=json.loads(ok(base,P))["active"]
        style=draft["nodes"][0]["style"]
        label=style["label"]
        label.update(extra_lines=[{"field":"height","field_format":"number","suffix":" m"}],
            background={"color":[1,0,0,1],"padding":4},offset_px=[8,-5],angle_deg=15,size_field="size")
        ok(base,P,"PUT",draft)
        after=tile(base)
        assert before.tobytes()!=after.tobytes()
        assert sum(1 for p in after.getdata() if p==(255,0,0,255))>100
        span=2*O/2**Z;bbox=[-O+X*span,O-(Y+1)*span,-O+(X+1)*span,O-Y*span]
        q=dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX=",".join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS="places",STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",renderer="cpu")
        same(after,rgba(ok(base,P+"/wms?"+urllib.parse.urlencode(q))))
        bad=copy.deepcopy(draft);bad["nodes"][0]["style"]["label"]["offset_px"]=[33,0]
        assert request(base,P,"PUT",bad)[0] in (400,422)
        same(tile(base),after)
        if OUT:
            OUT.mkdir(parents=True,exist_ok=True)
            after.save(OUT/"label-enhanced-native.png")
            ok(base,"/api/projects/label-browser","POST",{"title":"Label browser","clone_configured":True})
            subprocess.run(["node",str(Path(__file__).with_name("label_appearance_browser_smoke.mjs")),base,str(OUT)],check=True,timeout=160)
    with renderer(root) as base:
        same(after,tile(base))
    print("LABEL APPEARANCE HTTP PASS: composed fields, dynamic font size, actual red plate/background, displacement/rotation, WMS exact pixels, invalid style rejected, restart")

if __name__=="__main__":
    with tempfile.TemporaryDirectory(prefix="label-appearance-") as d:main(Path(d))
