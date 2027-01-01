"""Actual native night fog scattering from one marked streetlamp aperture.
Synthetic diagnostic geometry and weather; not an observed location.
Optional third arg: previous equivalent native binary for before/after proof."""
import io,json,math,os,re,socket,subprocess,sys,tempfile,time,urllib.request
from pathlib import Path
from PIL import Image
ROOT=Path(__file__).resolve().parents[1]
BIN=Path(sys.argv[1]).resolve();OUT=Path(sys.argv[2]).resolve();OUT.mkdir(parents=True,exist_ok=True)
WORLD=20037508.342789244;RADIUS=6378137.
Z=19;SIDE=256;N=1<<Z;X=Y=N//2-1;MPP=2*WORLD/(N*SIDE)
def ll(p):return [math.degrees(p[0]/RADIUS),math.degrees(math.atan(math.sinh(p[1]/RADIUS)))]
def pixel(p):return (math.floor((p[0]+WORLD)/MPP-X*SIDE),math.floor((WORLD-p[1])/MPP-Y*SIDE))
def polygon(x0,y0,x1,y1):return {"type":"Polygon","coordinates":[[ll(p) for p in [(x0,y0),(x1,y0),(x1,y1),(x0,y1),(x0,y0)]]]}
with tempfile.TemporaryDirectory(prefix="rustmap-street-light-") as work:
    tmp=Path(work)
    def source(name,geometry,style):
        path=tmp/(name+".geojson")
        path.write_text(json.dumps({"type":"FeatureCollection","features":[{"type":"Feature","properties":{},"geometry":geometry}]}))
        return {"id":name,"title":name,"kind":"geojson","path":str(path),"style":style}
    street=source("street",polygon(-32,-32,32,32),{"fill":[.71,.70,.67,1],"scene3d":{"role":"ground","material":{"kind":"asphalt"}}})
    lamps=source("lamps",{"type":"Point","coordinates":ll([-4,0])},{"scene3d":{"role":"auto","assets":{"asset":"streetlight","placement":"points","spacing_m":12,"height_m":6,"seed":4,"min_zoom":18,"detail_zoom":18}}})
    wall=source("wall",polygon(-.20,-13,.20,13),{"fill":[.35,.35,.35,1],"scene3d":{"role":"building","fixed_height_m":9,"material":{"kind":"masonry"}}})
    config=tmp/"config.json";config.write_text(json.dumps({"renderer":"cpu","view":{"lon":0,"lat":0,"zoom":19},"layers":[street,wall,lamps]}))
    def run(mode,binary,stage,cache_shared=False):
        with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
        base="http://127.0.0.1:"+str(port);env=dict(os.environ)
        env.update(MAP_CONFIG=str(config),MAP_RENDERER="cpu",MAP_GPU_VENDOR="any",MAP_REQUIRE_HARDWARE_GPU="0",MAP_PROJECTS_DIR=str(tmp/(stage+"-"+mode+"-projects")),MAP_DISK_TILE_CACHE_MODE="off",MAP_BIND="127.0.0.1:"+str(port),MAP_OBLIQUE_BACKEND=mode,MAP_AI_ENABLE="0",MAP_LOG_LEVEL="debug",MAP_LOG_FORMAT="text")
        if cache_shared:env.update(MAP_PROJECTS_DIR=str(tmp/(mode+"-cache-projects")),MAP_DISK_TILE_CACHE_MODE="read-write",MAP_DISK_TILE_CACHE_DIR=str(tmp/(mode+"-cache")),MAP_DISK_TILE_CACHE_EPOCH="street-fog-cache-proof",MAP_DISK_TILE_CACHE_MAX_MIB="32",MAP_DISK_TILE_CACHE_TTL_SECS="300")
        log=(OUT/(stage+"-"+mode+".log")).open("wb");p=subprocess.Popen([str(binary)],cwd=ROOT,env=env,stdout=log,stderr=subprocess.STDOUT)
        def get(path):
            with urllib.request.urlopen(base+path,timeout=60) as f:return f.read(),{k.lower():v for k,v in f.headers.items()}
        def draw(variant,layers,ray=False,lighting="night",weather="fog"):
            canvas=Image.new("RGBA",(512,512));t=time.monotonic();header=None
            for dy in range(2):
                for dx in range(2):
                    path=f"/tiles3d/{Z}/{X+dx}/{Y+dy}.png?tilt=0&azimuth=135&quality=performance&lighting={lighting}&layers={layers}&weather={weather}&weather_intensity=100&weather_seed=42"
                    if ray:path+="&renderer=raytrace"
                    png,header=get(path);assert header["x-map-3d-backend"]==("cpu-bvh-raytrace" if ray else cap["renderer"]),header
                    canvas.paste(Image.open(io.BytesIO(png)).convert("RGBA"),(dx*256,dy*256))
            canvas.save(OUT/(stage+"-"+variant+".png"))
            return canvas,round(time.monotonic()-t,3)
        try:
            for _ in range(1200):
                assert p.poll() is None,"renderer exited"
                try:
                    if json.loads(get("/healthz")[0])["status"]=="ok":break
                except OSError:pass
                time.sleep(.1)
            else:raise AssertionError("renderer readiness")
            cap=json.loads(get("/tiles3d/capabilities")[0]);results={}
            if cache_shared:
                for name,layers,lighting,weather in [("fog","street,lamps","night","fog"),("no-lamps","street","night","fog"),("clear","street,lamps","night","clear"),("day","street,lamps","day","fog")]:
                    url=f"/tiles3d/{Z}/{X}/{Y}.png?tilt=0&azimuth=135&quality=performance&lighting={lighting}&layers={layers}&weather={weather}&weather_intensity=100&weather_seed=42"
                    _,h=get(url);results[name]=h.get("x-map-3d-cache")
                    assert get(url)[1].get("x-map-3d-cache")=="hit",(stage,name,"same request not cached")
                return results,cap.get("adapter")
            (OUT/(stage+"-"+mode+"-2d.png")).write_bytes(get(f"/tiles/street/{Z}/{X}/{Y}.png")[0])
            for backend,ray in ([(mode,False),("ray",True)] if mode=="cpu" else [(mode,False)]):
                images={}
                for name,layers,lighting,weather in [("fog","street,lamps","night","fog"),("wall","street,wall,lamps","night","fog"),("no-lamps","street","night","fog"),("clear","street,lamps","night","clear"),("day","street,lamps","day","fog")]:
                    # Render actual 2×2 sibling tiles; the same synthetic scene
                    # and settings are used by the baseline native binary.
                    images[name],elapsed=draw(backend+"-"+name,layers,ray,lighting,weather)
                    results[backend+"-"+name]=elapsed
            return results,cap.get("adapter")
        finally:
            p.terminate()
            try:p.wait(timeout=10)
            except subprocess.TimeoutExpired:p.kill();p.wait()
            log.close()
    stages=[("after",BIN)]
    if len(sys.argv)>3: stages.insert(0,("before",Path(sys.argv[3]).resolve()))
    elapsed={};adapter=None
    for stage,binary in stages:
        cpu,_=run("cpu",binary,stage);gpu,adapter=run("wgpu",binary,stage)
        elapsed[stage]={**cpu,**gpu}
    near,across,far=map(pixel,([-5.,0.],[1.,0.],[27.,0.]))
    roi_lo=pixel([.7,3]);roi_hi=pixel([3.,-3]);across_roi=[(x,y) for y in range(roi_lo[1],roi_hi[1]+1) for x in range(roi_lo[0],roi_hi[0]+1)]
    results={}
    for backend in ["cpu","ray","wgpu"]:
        # The real native pass has to run, with actual geometry visibility
        # and nonempty integration; clear and day path do not need it.
        log=(OUT/("after-"+("wgpu" if backend=="wgpu" else "cpu")+".log")).read_text()
        label={"cpu":"cpu-reference","ray":"cpu-bvh-raytrace","wgpu":"wgpu-"}[backend]
        counts=[int(n) for line in log.splitlines() if "local street-lamp fog single scattering" in line and f'backend="{label}' in line for n in re.findall(r"illuminated_pixels=(\d+)",line)]
        assert counts and max(counts)>100,(backend,counts)
        load=lambda stage,name: Image.open(OUT/(stage+"-"+backend+"-"+name+".png")).convert("RGBA")
        after=load("after","fog");wall=load("after","wall")
        assert after.getpixel(near)[0]>after.getpixel(far)[0],backend
        assert after.getpixel(across)[0]>wall.getpixel(across)[0],backend
        if len(stages)==2:
            before=load("before","fog");wallbefore=load("before","wall")
            a,b=before.getpixel(near),after.getpixel(near)
            changed_across=[p for p in across_roi if after.getpixel(p)[0]>before.getpixel(p)[0]]
            assert b[0]>a[0] and changed_across,(backend,a,b,len(changed_across))
            witness=changed_across[len(changed_across)//2];c,d=before.getpixel(witness),after.getpixel(witness)
            assert all(wallbefore.getpixel(p)==wall.getpixel(p) for p in across_roi),(backend,"wall blocks local scattering across ROI")
            assert before.getpixel(far)==after.getpixel(far),(backend,"finite distance")
            for name in ["no-lamps","clear","day"]:assert load("before",name).tobytes()==load("after",name).tobytes(),(backend,name)
            results[backend]={"near_before":a,"near_after":b,"across_before":c,"across_after":d,"across_changed_pixels":len(changed_across),"wall_exact":True,"far_exact":True,"clear_day_empty_exact":True,"changed_pixels":sum(q!=r for q,r in zip(before.getdata(),after.getdata()))}
    cache_proof={}
    if len(stages)==2:
        for mode in ["cpu","wgpu"]:assert (OUT/("before-"+mode+"-2d.png")).read_bytes()==(OUT/("after-"+mode+"-2d.png")).read_bytes(),(mode,"2D changed")
        previous,_=run("cpu",stages[0][1],"cache-before",True);current,_=run("cpu",BIN,"cache-after",True)
        assert previous=={"fog":"rendered","no-lamps":"rendered","clear":"rendered","day":"rendered"},previous
        # The outer persistent namespace intentionally binds the exact
        # executable SHA-256, so every variant is cold after an upgrade.
        # Within that namespace the variant-specific render stamp stays
        # independent and exact on both repeated GET and process restart.
        assert current==previous,current
        restarted,_=run("cpu",BIN,"cache-restart",True)
        assert restarted=={"fog":"hit","no-lamps":"hit","clear":"hit","day":"hit"},restarted
        cache_proof={"previous":previous,"new_executable":current,"same_executable_restart":restarted}
    result={"synthetic_fixture":True,"comparison":results,"elapsed_s":elapsed,"adapter":adapter,"cache_isolation":cache_proof,"single_scattering_not_gi":True}
    print(json.dumps(result,indent=2));(OUT/"metrics.json").write_text(json.dumps(result,indent=2))
