"""Opt-in real native 3D GPU route, using synthetic checked-in fixture.
Run with VK_ICD_FILENAMES and MAP_GPU_BACKEND set to test software Vulkan;
never infer hardware acceleration from a successful shader render.
"""
import io, json, math, os, socket, subprocess, sys, tempfile, time, urllib.request
from PIL import Image
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
BIN=Path(sys.argv[1]).resolve();OUT=Path(sys.argv[2]).resolve();OUT.mkdir(parents=True,exist_ok=True)
def get(base,path):
    t=time.perf_counter()
    with urllib.request.urlopen(base+path,timeout=60) as r:
        body=r.read();headers={k.lower():v for k,v in r.headers.items()}
    return body,headers,(time.perf_counter()-t)*1000
def send(base,path,method,payload):
    req=urllib.request.Request(base+path,data=json.dumps(payload).encode(),method=method,headers={"Content-Type":"application/json"})
    with urllib.request.urlopen(req,timeout=60) as r:return json.loads(r.read())
with tempfile.TemporaryDirectory(prefix="rustmap-pbr-http-") as tmp,(OUT/"server.log").open("wb") as log:
    tmp=Path(tmp);env=dict(os.environ)
    env.update(MAP_CONFIG=str(ROOT/"config.json"),MAP_RENDERER="cpu",MAP_GPU_VENDOR="any",MAP_REQUIRE_HARDWARE_GPU="0",MAP_PROJECTS_DIR=str(tmp/"projects"),MAP_DISK_TILE_CACHE_MODE="read-write",MAP_DISK_TILE_CACHE_DIR=str(tmp/"cache"),MAP_DISK_TILE_CACHE_EPOCH="oblique-pbr-smoke",MAP_DISK_TILE_CACHE_MAX_MIB="32",MAP_DISK_TILE_CACHE_TTL_SECS="300",MAP_LOG_LEVEL="debug",MAP_LOG_FORMAT="json",MAP_AI_ENABLE="0")
    # Use an independently opened process per backend with same durable store.
    def start(mode):
        with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
        base=f"http://127.0.0.1:{port}";env.update(MAP_OBLIQUE_BACKEND=mode,MAP_BIND=f"127.0.0.1:{port}")
        p=subprocess.Popen([str(BIN)],cwd=ROOT,env=env,stdout=log,stderr=subprocess.STDOUT)
        for _ in range(1200):
            if p.poll() is not None:raise AssertionError("renderer exited")
            try:
                if json.loads(get(base,"/healthz")[0])["status"]=="ok":return p,base
            except OSError:pass
            time.sleep(.1)
        p.terminate();raise AssertionError("renderer readiness")
    def stop(p):
        p.terminate()
        try:p.wait(timeout=10)
        except subprocess.TimeoutExpired:p.kill();p.wait()
    project="/api/projects/oblique-pbr-fixture"
    z=17;n=1<<z;lon,lat=37.596,55.746;x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
    path=project+f"/tiles3d/{z}/{x}/{y}.png?tilt=45&azimuth=135&lighting=day"
    def mat(kind,roughness=.78):
        return {"kind":kind,"roughness":roughness,"metallic":0.0,"ao":.92,"normal_strength":.32,"displacement_m":0.0,"emissive":[0,0,0]}
    # First actual synthetic source footprint, close enough to resolve facade
    # panes. Test its native tiles, not a supplied screenshot or UI overlay.
    footprint=json.loads((ROOT/"data/buildings.geojson").read_text())["features"][0]["geometry"]["coordinates"][0]
    cx=(min(p[0] for p in footprint)+max(p[0] for p in footprint))/2
    cy=(min(p[1] for p in footprint)+max(p[1] for p in footprint))/2
    closez=19;cn=1<<closez
    # Mid-eave view shift is around half the projected height at this
    # camera. Request all four children of the aligned extent.
    closex=int((cx+180)/360*cn)&~1;closey=int((1-math.asinh(math.tan(math.radians(cy)))/math.pi)/2*cn)&~1
    def close_night(base,mode):
        count=0
        for dy in range(2):
            for dx in range(2):
                url=project+f"/tiles3d/{closez}/{closex+dx}/{closey+dy}.png?tilt=45&azimuth=135&lighting=night&quality=performance&layers=buildings"
                if mode=="ray":url+="&renderer=raytrace"
                raw,headers,_=get(base,url)
                assert headers["x-map-3d-backend"]==("cpu-bvh-raytrace" if mode=="ray" else cap["renderer"]),headers
                with Image.open(io.BytesIO(raw)) as im:
                    count+=sum(r>150 and r>g*1.1 and g>b*1.35 and a>0 for r,g,b,a in im.convert("RGBA").getdata())
                (OUT/f"{mode}-close-night-{dx}-{dy}.png").write_bytes(raw)
        assert count>20,(mode,"no visible warm facade emission",count)
        return count
    p,base=start("cpu")
    try:
        cap=json.loads(get(base,"/tiles3d/capabilities")[0]);assert cap["renderer"]=="cpu-reference" and not cap["pbr"]
        created=send(base,project,"POST",{"title":"Native PBR fixture","clone_configured":True});draft=created["active"]
        building=next(v for v in draft["nodes"] if v["id"]=="buildings")
        building["style"]["scene3d"]={"role":"building","fixed_height_m":24,"fallback_height_m":10,"height_field":"height","levels_field":"building:levels","level_height_m":3.2,"color":[175,157,129],"material":mat("masonry"),"building_appearance":{"roof_shape":"flat","roof_texture":False,"facade_windows":True,"detail_zoom":18,"surface_texture":False}}
        saved=send(base,project,"PUT",draft);assert saved["active"]["nodes"]
        cpu,h,cpu_ms=get(base,path);assert h["x-map-3d-backend"]=="cpu-reference" and h["x-map-3d-cache"]=="rendered"
        assert get(base,path)[0]==cpu
        cpu_windows=close_night(base,"cpu")
        ray_windows=close_night(base,"ray")
    finally:stop(p)
    p,base=start("wgpu")
    try:
        cap=json.loads(get(base,"/tiles3d/capabilities")[0]);assert cap["pbr"] and cap["renderer"].startswith("wgpu-") and cap["adapter"]
        day,h,cold_ms=get(base,path);assert h["x-map-3d-backend"]==cap["renderer"] and h["x-map-3d-cache"]=="rendered" and day!=cpu
        warm,h,warm_ms=get(base,path);assert day==warm and h["x-map-3d-cache"]=="hit"
        sib=project+f"/tiles3d/{z}/{x^1}/{y}.png?tilt=45&azimuth=135&lighting=day";_,h,sibling_ms=get(base,sib);assert h["x-map-3d-cache"]=="hit"
        night,h,night_ms=get(base,path.replace("lighting=day","lighting=night"));assert night!=day and h["x-map-3d-cache"]=="rendered"
        gpu_windows=close_night(base,"wgpu")
        dawn,h,_=get(base,path.replace("lighting=day","lighting=dawn")+"&quality=performance")
        assert h["x-map-3d-backend"]==cap["renderer"] and h["x-map-3d-cache"]=="rendered" and dawn!=day
        sunset,h,_=get(base,path.replace("lighting=day","lighting=sunset")+"&quality=performance")
        assert h["x-map-3d-backend"]==cap["renderer"] and h["x-map-3d-cache"]=="rendered" and sunset!=dawn
        (OUT/"gpu-dawn.png").write_bytes(dawn);(OUT/"gpu-sunset.png").write_bytes(sunset)
        draft=saved["active"];building=next(v for v in draft["nodes"] if v["id"]=="buildings");building["style"]["scene3d"]["material"]=mat("unlit",.95)
        revision=send(base,project,"PUT",draft);assert revision["revision"]!=saved["revision"]
        changed,h,changed_ms=get(base,path);assert changed!=day and h["x-map-3d-cache"]=="rendered"
        assert (get(base,path)[0])==changed
    finally:stop(p)
    p,base=start("wgpu")
    try:
        persisted,h,restart_ms=get(base,path);assert persisted==changed and h["x-map-3d-cache"]=="hit" and h["x-map-3d-backend"]==cap["renderer"]
    finally:stop(p)
    for name,png in [("cpu",cpu),("gpu-day",day),("gpu-night",night),("gpu-material-change",changed)]:(OUT/(name+".png")).write_bytes(png)
    result={"synthetic_fixture":True,"warm_close_window_pixels":{"cpu_reference":cpu_windows,"cpu_bvh":ray_windows,"wgpu":gpu_windows},"adapter":cap["adapter"],"backend":cap["renderer"],"cpu_tile_ms":cpu_ms,"gpu_cold_http_ms":cold_ms,"gpu_warm_http_ms":warm_ms,"gpu_sibling_http_ms":sibling_ms,"gpu_night_http_ms":night_ms,"material_change_http_ms":changed_ms,"gpu_restart_disk_hit_ms":restart_ms,"backend_separated_cache":True,"material_change_invalidated":True,"same_backend_warm_and_disk_bytes":True}
    print(json.dumps(result,indent=2));(OUT/"metrics.json").write_text(json.dumps(result,indent=2))
