"""Presentation evidence from a real imported public Monaco PBF and Studio.

No route interception, mocked requests, generated map backgrounds or external
tile service. An isolated CI project can safely change only its home view.
"""
import hashlib, io, json, math, os, re, sys, time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import Request, urlopen
from PIL import Image, ImageDraw, ImageFont
from playwright.sync_api import sync_playwright
base,out=sys.argv[1:]; out=Path(out); out.mkdir(parents=True,exist_ok=True)
center=(7.4237,43.7384); area="Monaco"
projects=[("example-russian-topo","ru","Russian topographic"),("example-osm-overview","en","OSM overview"),("example-european-topo","en","European topographic"),("example-usgs-civil","en","USGS-inspired civilian")]
def request(path,body=None):
    raw=None if body is None else json.dumps(body).encode()
    req=Request(base+path,data=raw,method="GET" if raw is None else "PUT",headers={"Content-Type":"application/json"})
    with urlopen(req,timeout=180) as r:
        return r.read(),{k.lower():v for k,v in r.headers.items()}
def js(path,body=None):return json.loads(request(path,body)[0])
def nonblank(im):
    small=im.convert("RGB").resize((192,192))
    colors=small.getcolors(192*192)
    return len(colors)>80 and max(n for n,_ in colors)<192*192*.995
health=js("/healthz"); assert health["status"]=="ok" and "OpenStreetMap" in health["attribution"],health
counts=json.loads((out/"actual-postgis-counts.json").read_text())
assert min(counts[k] for k in ("points","lines","polygons"))>0,counts
listing=js("/api/projects")
assert {p[0] for p in projects}<={p["id"] for p in listing["projects"]},listing
receipt={"commit":os.environ.get("GITHUB_SHA"),"source":os.environ["SHOWCASE_SOURCE"],"sha256":os.environ["OSM_SHA256"],"license":"Open Database License (ODbL) 1.0; © OpenStreetMap contributors","attribution":"https://www.openstreetmap.org/copyright","extract_provider":"Geofabrik public download server","location":area,"center_lonlat":center,"terrain":"off; no DEM or invented contours","postgis":counts,"renderer":"CPU isolated actual Docker example","views":[]}
# Real project-scoped WMS geometry and PNG at the same native datum.
O=20037508.342789244;cx=O*center[0]/180;cy=O*math.asinh(math.tan(math.radians(center[1])))/math.pi
def native_wms(project,z=16):
    layers=js("/api/projects/"+project+"/layers")
    ids=[l["id"] for l in layers if l["visible"] and l["opacity"]>0 and l["min_zoom"]<=z<=l["max_zoom"]]
    size=512; half=O/(2**z)*size/256
    params=dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX=",".join(map(str,[cx-half,cy-half,cx+half,cy+half])),WIDTH=size,HEIGHT=size,LAYERS=",".join(ids),STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",DECLUTTER="shared",BUFFER=4,PRIORITIES=",".join(map(str,range(len(ids)))),renderer="cpu")
    raw,h=request("/api/projects/"+project+"/wms?"+urlencode(params)); assert h.get("x-map-partial","").lower()!="true",h
    img=Image.open(io.BytesIO(raw));assert img.size==(size,size) and nonblank(img),project
    name=project+"-native-z16.png";(out/name).write_bytes(raw)
    return {"name":name,"sha256":hashlib.sha256(raw).hexdigest(),"size":[size,size],"native_zoom":z,"layers":ids,"bbox_3857":[cx-half,cy-half,cx+half,cy+half]}
with sync_playwright() as pw:
    browser=pw.chromium.launch(executable_path=os.environ["SHOWCASE_BROWSER"],args=["--no-sandbox","--disable-dev-shm-usage","--disable-gpu"])
    page=browser.new_page(viewport={"width":1600,"height":1000},device_scale_factor=1)
    page.set_default_timeout(120000)
    responses=[];errors=[]
    def inspect(r):
        if "/composite" in r.url or "/tiles/" in r.url or "/wms?" in r.url:
            responses.append({"path":r.url.replace(base,""),"status":r.status,"partial":r.headers.get("x-map-partial"),"type":r.headers.get("content-type","")})
    page.on("response",inspect);page.on("pageerror",lambda e:errors.append(str(e)))
    shots=[]
    def settle(zoom):
        page.locator("#zoomLabel").wait_for()
        page.wait_for_function(r"""z=>document.querySelector('#zoomLabel')?.textContent === 'z'+z && /PNG\s*·\s*[1-9]/.test(document.querySelector('#tileStatus')?.textContent || '') && !document.querySelector('#tileStatus .spinning, .map-tile-error')""",arg=zoom,timeout=120000)
        page.wait_for_timeout(500)
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth+1"),page.url
    def capture(name,lang,project,z,label):
        settle(z)
        file=out/(name+".png");page.screenshot(path=str(file))
        # Verify the real map viewport contains detail, not a blank base.
        map_im=Image.open(io.BytesIO(page.locator(".map-viewport").screenshot()))
        assert nonblank(map_im),(name,"blank map viewport")
        assert page.evaluate("document.documentElement.lang")==lang
        success=[r for r in responses if r["status"]==200 and "image/png" in r["type"] and r["partial"]!="true" and "/api/projects/"+project+"/" in r["path"]]
        assert success,(name,responses[-12:])
        assert not errors,errors[-5:]
        digest=hashlib.sha256(file.read_bytes()).hexdigest()
        receipt["views"].append({"name":file.name,"sha256":digest,"locale":lang,"project":project,"zoom":z,"http_png_responses":len(success),"label":label,"size":[1600,1000]})
        shots.append((file,label))
    for project,lang,label in projects:
        prefix="/api/projects/"+project
        active=js(prefix)["active"];active["view"]={"lon":center[0],"lat":center[1],"zoom":16}
        changed=js(prefix,active);assert changed["applied"] and changed["active"]["view"]==active["view"]
        receipt["views"].append(native_wms(project))
        responses.clear();page.goto(base+"/?"+urlencode({"project":project,"lang":lang}),wait_until="domcontentloaded")
        capture(project+"-ui-z16",lang,project,16,label+" · z16")
        if project=="example-russian-topo":
            # Actual user-facing zoom buttons and language change; no map
            # coordinates or screenshots are manufactured by JavaScript.
            page.get_by_role("button",name="Приблизить",exact=True).click()
            capture(project+"-ui-z17","ru",project,17,"Zoom in · z17")
            page.locator(".layer-row .layer-name").first.click()
            capture(project+"-style-editor-z17","ru",project,17,"Layer styling · z17")
            page.locator(".studio-language").select_option("en")
            capture(project+"-english-z17","en",project,17,"English interface · z17")
    browser.close()
assert len(set(v["sha256"] for v in receipt["views"] if "-native-" in v["name"]))==4,"actual four different native styles"
# Lightweight edited montage and step sequence from unaltered actual shots.
# Caption bars are editorial context outside the actual screenshot.
def card(file,label,width=1000):
    im=Image.open(file).convert("RGB");im.thumbnail((width,625),Image.Resampling.LANCZOS)
    card=Image.new("RGB",(width,im.height+65),(17,26,38));card.paste(im,((width-im.width)//2,0));d=ImageDraw.Draw(card)
    font=ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",19)
    small=ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",13)
    d.text((22,im.height+7),label,fill=(245,249,255),font=font)
    d.text((22,im.height+36),"Actual Studio • Monaco PBF • © OpenStreetMap contributors (ODbL)",fill=(167,189,213),font=small)
    return card
frames=[card(file,label) for file,label in shots]
gif=out/"monaco-studio-workflow.gif";frames[0].save(gif,save_all=True,append_images=frames[1:],duration=[1200]*len(frames),loop=0,optimize=True)
assert len(frames)>=7 and gif.stat().st_size<12_000_000
thumbs=[card(file,label,760) for file,label in shots if "-ui-z16" in file.name]
h=max(x.height for x in thumbs);montage=Image.new("RGB",(1520,2*h),(17,26,38))
for i,im in enumerate(thumbs):montage.paste(im,((i%2)*760,(i//2)*h))
montage.save(out/"monaco-style-overview.webp",quality=92,method=6)
receipt["motion"]={"file":gif.name,"frames":len(frames),"duration_ms":1200*len(frames),"note":"Edited sequence of real settled browser frames; real zoom and language interactions, no synthetic map motion."}
(out/"showcase-manifest.json").write_text(json.dumps(receipt,ensure_ascii=False,indent=2)+"\n")
print("REAL_PBF_SHOWCASE_OK",len(receipt["views"]),"actual browser/native views, source",receipt["sha256"],"frames",len(frames),flush=True)
