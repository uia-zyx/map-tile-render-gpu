"""Actual regional civilian marginalia evidence. No invented source/terrain."""
import json,sys,urllib.request,shutil,time,itertools,math
from pathlib import Path
from datetime import datetime,timezone
from PIL import Image
base,source,provenance_file,out=sys.argv[1:5]
from regional_export_scope import regional_export_scope
base,regional_gate=regional_export_scope(base,source)
out=Path(out);out.mkdir(parents=True,exist_ok=True)
prov=json.load(open(provenance_file))
def call(path,body=None,timeout=60):
    return urllib.request.urlopen(urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),headers={"Content-Type":"application/json"}),timeout=timeout)
def obj(path,body=None):
    with call(path,body) as r:return json.load(r)
caps=obj("/exports/sheets/capabilities")
assert caps["available"]
layers=[l["id"] for l in obj("/layers") if l["visible"]]
health=obj("/healthz")
tula=source=="tula";center=[37.6408828308,54.1982493992] if tula else [7.4245,43.7384]
templates=["soviet","american","european"] if tula else ["european"]
for template in templates:
    req=dict(template=template,center=center,pixels=2000,scale=25000,dpi=300,layers=layers,
             title="Тульская область" if tula else "Synthetic diagnostic · not Tula",
             renderer="cpu",priorities=list(range(len(layers))),buffer=4,order="civil",series="auto")
    plan=obj("/exports/sheets/plan",req)
    name=f"{source}-marginalia-{template}-1-25000-2000"
    path=out/(name+".png");t=time.monotonic()
    with call("/exports/sheets",req,timeout=1900) as response:
        assert response.headers["Content-Type"]=="image/png"
        size=int(response.headers["Content-Length"])
        with open(path,"wb") as f:shutil.copyfileobj(response,f,256*1024)
    assert path.stat().st_size==size
    with Image.open(path) as im:
        assert im.size==(2000,2000) and abs(im.info["dpi"][0]-plan["dpi"])<.1
        m=json.loads(im.info["Map sheet"]);assert m["crs"]==plan["crs"] and m["projected_bbox"]==plan["projected_bbox"]
        assert m["attribution"]==health["attribution"]
        boxes=m["layout_text_boxes"];texts=m["layout_texts"]
        assert len(boxes)==len(texts)>25
        assert not any(a[0]<b[2] and a[2]>b[0] and a[1]<b[3] and a[3]>b[1] for a,b in itertools.combinations(boxes,2))
        assert not any("unavailable" in x.lower() or "не подключён" in x.lower() for x in texts)
        actual=m["source_provenance"];assert actual["source_id"]==prov["source_id"]=="regional" and actual["sha256"]==prov["sha256"]
        assert actual["replication_timestamp"]==prov["replication_timestamp"]
        if actual["replication_timestamp"]:
            vintage=datetime.fromisoformat(actual["replication_timestamp"].replace("Z","+00:00")).strftime("%Y-%m-%d %H:%M UTC")
            assert any(vintage in x for x in texts)
        else:assert not any("Data snapshot:" in x or "Снимок данных:" in x for x in texts)
        assert not any(any(t in x for t in ("SHA-256","osm2pgsql","PostGIS","native XYZ","Map layers","Слои")) for x in texts)
        assert not any(layer["title"] in texts for layer in m["legend"])
        # A regional example without DEM must not print contour/datum/slope
        # chart fields at all. The machine-readable metadata stays empty.
        assert m["contours"]==[] and m["contour_interval_m"] is None and m["vertical_datum"] is None
        assert not any(any(t in x for t in ("Contour interval","Сечение горизонталей","Vertical datum","Высоты:","Заложения","Contour spacing")) for x in texts)
        o=m["orientation"];mag=o["magnetic"];assert math.isfinite(o["convergence_deg"])
        assert abs(o["true_north_clockwise_from_grid_deg"]+o["convergence_deg"])<1e-8
        if tula:assert -3<o["convergence_deg"]<0
        day=datetime.now(timezone.utc).date()
        if 2025<=day.year<2030:
            assert mag["available"] and mag["model"]=="WMM2025" and mag["date"]==day.isoformat()
            assert mag["altitude_m"]==0 and "ellipsoid" in mag["altitude_reference"]
            assert mag["h_nt"]>=6000 and abs(mag["uncertainty_deg"]-math.sqrt(.26**2+(5417/mag["h_nt"])**2))<1e-10
            assert mag["validation"]=="NOAA published WMM2025 reference points"
            assert any("WMM2025" in x for x in texts)
            if tula:assert 8<mag["declination_deg"]<15 and .3<mag["uncertainty_deg"]<.6
        else:assert not any("WMM2025" in x for x in texts)
        if template=="soviet":assert "Ориентирование" in texts and any("В 1 см" in x for x in texts)
        elif template=="american":assert any(x.endswith(" mi") or x.endswith(" ft") for x in texts) and "Adjoining geographic cells" in texts
        else:assert "Échelle / Scale" in texts
        mx,my,w,h=plan["map_rect"];crop=im.crop((mx+w//3,my+h//3,mx+2*w//3,my+2*h//3))
        assert len(crop.resize((256,256)).getcolors(65537))>10
        im.crop((0,int(im.height*.84),im.width,im.height)).save(out/(name+"-native-footer.png"))
        im.crop((0,0,im.width,int(im.height*.15))).save(out/(name+"-native-header.png"))
        im.thumbnail((1600,1600),Image.Resampling.LANCZOS);im.save(out/(name+"-preview.png"))
        (out/(name+".json")).write_text(json.dumps(m,ensure_ascii=False,indent=2))
    print("ACTUAL civil marginalia",name,size,"bytes",round(time.monotonic()-t,1),"seconds; convergence",o["convergence_deg"],"magnetic",mag.get("declination_deg"),"uncertainty",mag.get("uncertainty_deg"),"PBF header",actual["replication_timestamp"],"text boxes",len(boxes),flush=True)

if regional_gate is not None:
    regional_gate.verify_no_direct()
