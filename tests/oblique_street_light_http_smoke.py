"""Actual close night tiles: one explicit streetlamp and real receiver mesh.
Sources are a synthetic diagnostic fixture, not sampled streets or lighting."""
import io,json,math,os,socket,subprocess,sys,tempfile,time,urllib.request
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
    def run(mode):
        with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
        base="http://127.0.0.1:"+str(port);env=dict(os.environ)
        env.update(MAP_CONFIG=str(config),MAP_RENDERER="cpu",MAP_GPU_VENDOR="any",MAP_REQUIRE_HARDWARE_GPU="0",MAP_PROJECTS_DIR=str(tmp/(mode+"-projects")),MAP_DISK_TILE_CACHE_MODE="off",MAP_BIND="127.0.0.1:"+str(port),MAP_OBLIQUE_BACKEND=mode,MAP_AI_ENABLE="0",MAP_LOG_LEVEL="debug")
        log=(OUT/(mode+".log")).open("wb");p=subprocess.Popen([str(BIN)],cwd=ROOT,env=env,stdout=log,stderr=subprocess.STDOUT)
        def get(path):
            with urllib.request.urlopen(base+path,timeout=60) as f:return f.read(),dict(f.headers)
        def draw(variant,layers,ray=False,lighting="night"):
            canvas=Image.new("RGBA",(512,512));t=time.monotonic();header=None
            for dy in range(2):
                for dx in range(2):
                    path=f"/tiles3d/{Z}/{X+dx}/{Y+dy}.png?tilt=0&azimuth=135&quality=performance&lighting={lighting}&layers={layers}"
                    if ray:path+="&renderer=raytrace"
                    png,header=get(path);assert header["x-map-3d-backend"]==("cpu-bvh-raytrace" if ray else cap["renderer"]),header
                    canvas.paste(Image.open(io.BytesIO(png)).convert("RGBA"),(dx*256,dy*256))
            canvas.save(OUT/(variant+".png"))
            return canvas,round(time.monotonic()-t,3)
        try:
            for _ in range(1200):
                assert p.poll() is None,"renderer exited"
                try:
                    if json.loads(get("/healthz")[0])["status"]=="ok":break
                except OSError:pass
                time.sleep(.1)
            else:raise AssertionError("renderer readiness")
            cap=json.loads(get("/tiles3d/capabilities")[0])
            assert not cap["adapter"] or cap["adapter"]["hardware"] is False or mode=="wgpu"
            results={}
            for backend,ray in ([(mode,False),("ray",True)] if mode=="cpu" else [(mode,False)]):
                before,t0=draw(backend+"-before","street",ray)
                after,t1=draw(backend+"-after","street,lamps",ray)
                blocked0,_=draw(backend+"-wall-before","street,wall",ray)
                blocked1,_=draw(backend+"-wall","street,wall,lamps",ray)
                near,across,far=map(pixel,([-7.,0.],[4.,0.],[27.,0.]))
                a,b=before.getpixel(near),after.getpixel(near);c,d=before.getpixel(across),after.getpixel(across)
                assert b[0]>a[0]+15 and d[0]>c[0]+5,(backend,a,b,c,d)
                assert blocked0.getpixel(across)==blocked1.getpixel(across),(backend,blocked0.getpixel(across),blocked1.getpixel(across))
                assert before.getpixel(far)==after.getpixel(far),(backend,before.getpixel(far),after.getpixel(far))
                assert sum(q!=r for q,r in zip(before.getdata(),after.getdata()))>100
                results[backend]={"near_before":a,"near_after":b,"across_before":c,"across_after":d,"occluded":blocked1.getpixel(across),"far_unchanged":True,"before_s":t0,"after_s":t1}
            return results,cap.get("adapter")
        finally:
            p.terminate()
            try:p.wait(timeout=10)
            except subprocess.TimeoutExpired:p.kill();p.wait()
            log.close()
    cpu,_=run("cpu");gpu,adapter=run("wgpu")
    result={"synthetic_fixture":True,"all_backends":{**cpu,**gpu},"adapter":adapter,"direct_visibility_not_gi":True}
    print(json.dumps(result,indent=2));(OUT/"metrics.json").write_text(json.dumps(result,indent=2))
