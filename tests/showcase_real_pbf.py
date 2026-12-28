"""Presentation evidence from a real imported public Monaco PBF and Studio.

No route interception, mocked requests, generated map backgrounds or external
tile service. An isolated CI project can safely change only its home view.
"""
import hashlib, io, json, math, os, re, sys, time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import Request, urlopen
from PIL import Image, ImageDraw, ImageFont, ImageChops, ImageStat
from playwright.sync_api import sync_playwright
base,out=sys.argv[1:]; out=Path(out); out.mkdir(parents=True,exist_ok=True)
center=(7.4237,43.7384); area="Monaco"
WIDTH,HEIGHT=2560,1440
# Real built-in styles on the same geographic source. The bright and dark
# street palettes offer materially different color contrast from topo.
projects=[("showcase-russian-topo","russian-topo","ru","Topographic · Monaco"),("showcase-city-light","city-light","en","City light · Monaco"),("showcase-city-night","city-night","en","City night · Monaco")]
def request(path,body=None,method="PUT",revision=None):
    raw=None if body is None else json.dumps(body).encode()
    headers={"Content-Type":"application/json"}
    if revision:headers["If-Match"]='"'+revision+'"'
    req=Request(base+path,data=raw,method="GET" if raw is None else method,headers=headers)
    with urlopen(req,timeout=180) as r:
        return r.read(),{k.lower():v for k,v in r.headers.items()}
def js(path,body=None,method="PUT",revision=None):return json.loads(request(path,body,method,revision)[0])
def nonblank(im):
    small=im.convert("RGB").resize((192,192))
    colors=small.getcolors(192*192)
    return len(colors)>80 and max(n for n,_ in colors)<192*192*.995
health=js("/healthz"); assert health["status"]=="ok" and "OpenStreetMap" in health["attribution"],health
counts=json.loads((out/"actual-postgis-counts.json").read_text())
assert min(counts[k] for k in ("points","lines","polygons"))>0,counts
listing=js("/api/projects")
assert {p[1] for p in projects}<={p["id"] for p in listing["presets"]},listing
originals={p["id"]:js("/api/projects/"+p["id"])["active"] for p in listing["projects"]}
operator_catalog=js("/api/catalog")
assert not ({p[0] for p in projects}&set(originals))
for key,preset,lang,label in projects:
    created=js("/api/projects/"+key,{"title":label,"preset":preset},"POST")
    assert created["applied"] and created["id"]==key
    active=created["active"];active["view"]={"lon":center[0],"lat":center[1],"zoom":17}
    changed=js("/api/projects/"+key,active,revision=created.get("revision"))
    assert changed["applied"] and changed["active"]["view"]==active["view"]
assert js("/api/catalog")==operator_catalog
assert {k:js("/api/projects/"+k)["active"] for k in originals}==originals
receipt={"commit":os.environ.get("GITHUB_SHA"),"source":os.environ["SHOWCASE_SOURCE"],"sha256":os.environ["OSM_SHA256"],"license":"Open Database License (ODbL) 1.0; © OpenStreetMap contributors","attribution":"https://www.openstreetmap.org/copyright","extract_provider":"Geofabrik public download server","location":area,"center_lonlat":center,"terrain":"off; no DEM or invented contours","postgis":counts,"renderer":"CPU isolated actual Docker example","views":[]}
# Real project-scoped WMS geometry and PNG at the same native datum.
O=20037508.342789244;cx=O*center[0]/180;cy=O*math.asinh(math.tan(math.radians(center[1])))/math.pi
def native_wms(project,z=17):
    layers=js("/api/projects/"+project+"/layers")
    ids=[l["id"] for l in layers if l["visible"] and l["opacity"]>0 and l["min_zoom"]<=z<=l["max_zoom"]]
    size=512
    # Tile-aligned exactly 2x2 at requested z, never an oversized
    # nonaligned 3x3 query subject to overview downsampling.
    span=2*O/(2**z);ax=-O+round((cx+O)/span)*span;ay=O-round((O-cy)/span)*span
    bbox=[ax-span,ay-span,ax+span,ay+span]
    assert 4*len(ids)<=128,(project,"native detail budget",len(ids))
    params=dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX=",".join(map(str,bbox)),WIDTH=size,HEIGHT=size,LAYERS=",".join(ids),STYLES="",FORMAT="image/png",TRANSPARENT="TRUE",DECLUTTER="shared",BUFFER=4,PRIORITIES=",".join(map(str,range(len(ids)))),renderer="cpu")
    raw,h=request("/api/projects/"+project+"/wms?"+urlencode(params)); assert h.get("x-map-partial","").lower()!="true",h
    img=Image.open(io.BytesIO(raw));assert img.size==(size,size) and nonblank(img),project
    name=project+f"-native-z{z}.png";(out/name).write_bytes(raw)
    return {"name":name,"sha256":hashlib.sha256(raw).hexdigest(),"size":[size,size],"native_zoom":z,"layers":ids,"bbox_3857":bbox}
with sync_playwright() as pw:
    browser=pw.chromium.launch(executable_path=os.environ["SHOWCASE_BROWSER"],args=["--no-sandbox","--disable-dev-shm-usage","--disable-gpu"])
    page=browser.new_page(viewport={"width":WIDTH,"height":HEIGHT},device_scale_factor=1,color_scheme="light")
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
    def capture(name,lang,project,z,label,require_after=None):
        settle(z)
        file=out/(name+".png");page.screenshot(path=str(file))
        # Verify the real map viewport contains detail, not a blank base.
        map_im=Image.open(io.BytesIO(page.locator(".map-viewport").screenshot()))
        assert nonblank(map_im),(name,"blank map viewport")
        assert page.evaluate("document.documentElement.lang")==lang
        success=[r for r in responses if r["status"]==200 and "image/png" in r["type"] and r["partial"]!="true" and "/api/projects/"+project+"/" in r["path"]]
        assert success,(name,responses[-12:])
        if require_after is not None:
            fresh=[r for r in responses[require_after:] if r["status"]==200 and "image/png" in r["type"] and r["partial"]!="true" and "/api/projects/"+project+"/" in r["path"]]
            assert fresh,(name,"no new actual native image after real interaction")
        assert "OpenStreetMap" in page.locator(".map-attribution").inner_text(),(name,"missing source attribution")
        assert Image.open(file).size==(WIDTH,HEIGHT),name
        assert not errors,errors[-5:]
        digest=hashlib.sha256(file.read_bytes()).hexdigest()
        receipt["views"].append({"name":file.name,"sha256":digest,"locale":lang,"project":project,"zoom":z,"http_png_responses":len(success),"label":label,"size":[WIDTH,HEIGHT]})
        shots.append((file,label))
    def image_now():
        image=Image.open(io.BytesIO(page.locator(".map-viewport").screenshot())).convert("RGB")
        # A central actual map crop excludes all editor, status and
        # attribution overlays from the color-change pixel proof.
        w,h=image.size
        return image.crop((round(.18*w),round(.18*h),round(.82*w),round(.79*h)))
    def select_buildings(project,z):
        layer=next(l for l in js("/api/projects/"+project+"/layers") if l["id"]=="buildings")
        assert layer["visible"] and layer["opacity"]>0 and layer["min_zoom"]<=z<=layer["max_zoom"],layer
        page.locator('[data-node-id="buildings"] .layer-name').click()
        # Selection commits before the asynchronous catalog geometry lookup.
        # Wait for the selected title AND actual visible polygon editor, not
        # the previous title or the transient geometry-resolution placeholder.
        page.wait_for_function("title=>document.querySelector('.selected-title h2')?.textContent === title",arg=layer["title"])
        heading=page.locator(".style-editor .block-heading").filter(has_text=re.compile(r"Полигоны|Polygons"))
        heading.wait_for(state="visible",timeout=120000)
        assert heading.count()==1 and page.locator(".selected-title h2").inner_text()==layer["title"],(project,layer["title"])
        # The layer tree is scrolled to an actual visible building leaf, not
        # the overview background hidden at this zoom.
        return layer
    for project,preset,lang,label in projects:
        receipt["views"].append(native_wms(project))
        responses.clear();page.goto(base+"/?"+urlencode({"project":project,"lang":lang}),wait_until="domcontentloaded")
        if preset=="city-night":
            page.locator(".theme-toggle").click()
            assert page.evaluate("document.documentElement.dataset.theme")== "dark"
        capture(project+"-ui-z17",lang,project,17,label+" · z17",require_after=0)
        if preset=="russian-topo":
            before=len(responses)
            page.get_by_role("button",name="Приблизить",exact=True).click()
            capture(project+"-ui-z18","ru",project,18,"Topographic · actual zoom z18",require_after=before)
            select_buildings(project,18)
            capture(project+"-style-editor-z18","ru",project,18,"Visible building layer • styling")
            page.locator(".studio-language").select_option("en")
            capture(project+"-english-z18","en",project,18,"English interface · z18")
        elif preset=="city-light":
            before=len(responses)
            page.get_by_role("button",name="Zoom in",exact=True).click()
            capture(project+"-ui-z18","en",project,18,"City light · actual zoom z18",require_after=before)
            layer=select_buildings(project,18)
            assert not layer["style"].get("feature_fill"),"preset must expose plain fill"
            # Make an actual style edit through the color picker, apply the
            # draft, and show a verified new server PNG. No screenshot paint.
            fill=page.locator(".style-editor .color-field input[type=color]").first
            fill.wait_for(state="visible")
            assert fill.is_visible()
            old=image_now()
            page.wait_for_timeout(200)
            repeated=image_now();noise=ImageChops.difference(old,repeated)
            noise_ratio=sum(n for i,n in enumerate(noise.histogram()) if i%256>0)/(old.width*old.height*3)
            before=len(responses)
            fill.fill("#b78b6e")
            page.get_by_role("button",name="Apply",exact=True).click()
            capture(project+"-building-fill-live-z18","en",project,18,"Live building fill edit • actual PNG",require_after=before)
            changed=image_now();delta=ImageChops.difference(old,changed)
            diff_ratio=sum(n for i,n in enumerate(delta.histogram()) if i%256>0)/(changed.width*changed.height*3)
            assert diff_ratio>max(.01,noise_ratio*3),(project,"visible building paint did not change beyond repeat noise",diff_ratio,noise_ratio)
            receipt["building_edit_diff_channels"]=diff_ratio
            receipt["building_edit_repeat_noise"]=noise_ratio
    browser.close()
assert len(set(v["sha256"] for v in receipt["views"] if "-native-" in v["name"]))==3,"actual three different native styles"
native_views=[v for v in receipt["views"] if "-native-" in v["name"]]
assert len({tuple(v["bbox_3857"]) for v in native_views})==1
receipt["native_style_pixel_differences"]=[]
for i,a in enumerate(native_views):
    for b in native_views[i+1:]:
        aa=Image.open(out/a["name"]).convert("RGB");bb=Image.open(out/b["name"]).convert("RGB")
        hist=ImageChops.difference(aa,bb).histogram()
        changed=sum(n for k,n in enumerate(hist) if k%256>0)/(aa.width*aa.height*3)
        assert changed>.05,(a["name"],b["name"],changed)
        receipt["native_style_pixel_differences"].append({"a":a["name"],"b":b["name"],"changed_rgb_channel_fraction":changed})
light=next(v for v in native_views if "city-light" in v["name"]);night=next(v for v in native_views if "city-night" in v["name"])
luma=lambda v:ImageStat.Stat(Image.open(out/v["name"]).convert("L")).mean[0]/255
assert luma(light)-luma(night)>.10,(luma(light),luma(night),"night and day palettes visually indistinct")
receipt["native_light_mean_luma"]=luma(light);receipt["native_night_mean_luma"]=luma(night)
assert js("/api/catalog")==operator_catalog
assert {k:js("/api/projects/"+k)["active"] for k in originals}==originals
# Lightweight edited montage and step sequence from unaltered actual shots.
# Caption bars are editorial context outside the actual screenshot.
def card(file,label,width=1280):
    im=Image.open(file).convert("RGB");im.thumbnail((width,round(width*HEIGHT/WIDTH)),Image.Resampling.LANCZOS)
    card=Image.new("RGB",(width,im.height+65),(17,26,38));card.paste(im,((width-im.width)//2,0));d=ImageDraw.Draw(card)
    font=ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",19)
    small=ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",13)
    d.text((22,im.height+7),label,fill=(245,249,255),font=font)
    d.text((22,im.height+36),"Actual Studio • Monaco PBF • © OpenStreetMap contributors (ODbL)",fill=(167,189,213),font=small)
    return card
frames=[card(file,label) for file,label in shots]
gif=out/"monaco-studio-workflow.gif";frames[0].save(gif,save_all=True,append_images=frames[1:],duration=[1200]*len(frames),loop=0,optimize=True)
assert len(frames)>=7 and gif.stat().st_size<12_000_000
thumbs=[card(file,label,850) for file,label in shots if "-ui-z17" in file.name]
assert len(thumbs)==3
h=max(x.height for x in thumbs);montage=Image.new("RGB",(2550,h+58),(17,26,38))
for i,im in enumerate(thumbs):montage.paste(im,(i*850,0))
d=ImageDraw.Draw(montage);font=ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",18)
d.text((24,h+12),f"Real Monaco OSM PBF • {counts['points']:,} points / {counts['lines']:,} lines / {counts['polygons']:,} polygons • CPU/PostGIS • Same native datum • No DEM",font=font,fill=(245,249,255))
montage.save(out/"monaco-style-overview.webp",quality=92,method=6)
receipt["motion"]={"file":gif.name,"frames":len(frames),"duration_ms":1200*len(frames),"note":"Edited sequence of real settled browser frames; actual zoom, layer selection, language, theme and paint actions, no synthetic map motion."}
(out/"showcase-manifest.json").write_text(json.dumps(receipt,ensure_ascii=False,indent=2)+"\n")
print("REAL_PBF_SHOWCASE_OK",len(receipt["views"]),"actual browser/native views, source",receipt["sha256"],"frames",len(frames),flush=True)
