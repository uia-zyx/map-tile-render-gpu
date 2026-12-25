"""Native small and disk-backed large WMS: one vs four configurable workers.
Two independent cold processes, same real sample config, no provider calls.
"""
import io,json,math,os,socket,subprocess,sys,tempfile,time,urllib.parse,urllib.request
from pathlib import Path
from PIL import Image

binary=str(Path(sys.argv[1]).resolve())
config=str(Path(sys.argv[2]).resolve())
R=20037508.342789244
z=14;n=2**z
x=int((37.6+180)/360*n)
y=int((1-math.asinh(math.tan(math.radians(55.75)))/math.pi)/2*n)
span=2*R/n

def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        return sock.getsockname()[1]

def env_for(root,workers):
    env=os.environ.copy()
    (root/"projects").mkdir(exist_ok=True)
    (root/"patterns").mkdir(exist_ok=True)
    env.update(MAP_CONFIG=config,MAP_RENDERER="cpu",MAP_CPU_THREADS="2",
               MAP_PROJECTS_DIR=str(root/"projects"),MAP_PATTERNS_DIR=str(root/"patterns"),
               MAP_WMS_TILE_WORKERS=str(workers),MAP_POSTGIS_QUERY_CACHE_TTL_SECS="0")
    return env

def run(root,workers):
    listen=port()
    env=env_for(root,workers);env["MAP_BIND"]=f"127.0.0.1:{listen}"
    base=f"http://127.0.0.1:{listen}"
    def get(path,timeout=180):
        with urllib.request.urlopen(base+path,timeout=timeout) as r:
            return r.read(),r.headers
    with (root/"server.log").open("wb") as log:
        proc=subprocess.Popen([binary],env=env,stdout=log,stderr=subprocess.STDOUT)
        try:
            for _ in range(120):
                if proc.poll() is not None:raise AssertionError("renderer exited")
                try:
                    get("/healthz",1);break
                except OSError:time.sleep(.25)
            else:raise AssertionError("renderer did not become ready")
            caps=json.loads(get("/wms/capabilities")[0])
            assert caps["available"] is True,caps
            assert caps["tile_workers"]=={"small":workers,"large":workers,"maximum":4},caps
            output={}
            for name,nx,ny,shared in [("small",2,2,False),("shared",2,2,True),("large",9,2,True)]:
                bbox=(-R+x*span,R-(y+ny)*span,-R+(x+nx)*span,R-y*span)
                q=dict(SERVICE="WMS",VERSION="1.3.0",REQUEST="GetMap",CRS="EPSG:3857",
                    BBOX=",".join(map(str,bbox)),WIDTH=nx*256,HEIGHT=ny*256,
                    LAYERS="forest,roads,buildings",STYLES="",FORMAT="image/png",
                    TRANSPARENT="TRUE",renderer="cpu")
                if shared:q["DECLUTTER"]="shared"
                start=time.monotonic()
                data,h=get("/wms?"+urllib.parse.urlencode(q))
                elapsed=(time.monotonic()-start)*1000
                assert h["X-Map-Wms-Workers"]==str(workers),h
                im=Image.open(io.BytesIO(data)).convert("RGBA")
                assert im.size==(nx*256,ny*256) and im.getchannel("A").getbbox(),(name,im.size)
                output[name]=(data,im.tobytes())
                print("WMS worker config",workers,name,round(elapsed,2),"ms",flush=True)
            return output
        except BaseException:
            log.flush();print((root/"server.log").read_text(errors="replace")[-8000:]);raise
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()

with tempfile.TemporaryDirectory() as d:
    root=Path(d)
    for nworkers in (1,4,5):(root/str(nworkers)).mkdir()
    one=run(root/"1",1);four=run(root/"4",4)
    for name in one:
        assert one[name][1]==four[name][1],f"{name} RGBA mismatch"
        assert one[name][0]==four[name][0],f"{name} PNG mismatch"
    env=env_for(root/"5",5);env["MAP_BIND"]=f"127.0.0.1:{port()}"
    invalid=subprocess.run([binary],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=30)
    assert invalid.returncode and b"MAP_WMS_TILE_WORKERS must be auto or an integer from 1 to 4" in invalid.stdout,invalid.stdout[-1000:]
print("WMS worker configuration PASS: 1/4 small, shared, large PNG byte parity; invalid startup rejected")
