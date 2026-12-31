#!/usr/bin/env python3
"""Actual native GDAL composited XYZ; duplicate flight, pan/zoom return,
source-age independence, restart, source/style changes and partial exclusion."""
import concurrent.futures,contextlib,hashlib,io,json,os,pathlib,shutil,socket,subprocess,sys,tempfile,time
from urllib.request import Request,urlopen
from urllib.error import HTTPError
from PIL import Image

BIN=pathlib.Path(sys.argv[1]).resolve()
WARP=shutil.which("gdalwarp");TRANSLATE=shutil.which("gdal_translate")
assert WARP and TRANSLATE
PROJECT="/api/projects/return-tiles"
BODY={"layers":[{"id":"image"}],"renderer":"cpu","recover_sources":True}
def port():
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));return sock.getsockname()[1]
def call(base,path,body=None,method=None,status=200):
    req=Request(base+path,data=json.dumps(body).encode() if body is not None else None,
        method=method or ("POST" if body is not None else "GET"),headers={"Content-Type":"application/json"})
    try:
        with urlopen(req,timeout=60) as res:code,h,data=res.status,res.headers,res.read()
    except HTTPError as e:code,h,data=e.code,e.headers,e.read()
    assert code==status,(path,code,data[:400]);return h,data
def obj(base,path,body=None,method=None):
    return json.loads(call(base,path,body,method)[1])
def tile(base,z=4,x=8,y=8,body=BODY):
    h,png=call(base,PROJECT+f"/composite/{z}/{x}/{y}.png",body)
    assert png.startswith(b"\x89PNG\r\n\x1a\n")
    return h.get("X-Map-Cache"),h.get("X-Map-Partial"),png
def stats(base):return obj(base,PROJECT+"/healthz")["disk_tile_cache"]
def rgba(data):return Image.open(io.BytesIO(data)).convert("RGBA").getpixel((128,128))
def digest(data):return hashlib.sha256(data).hexdigest()

@contextlib.contextmanager
def renderer(root):
    base=f"http://127.0.0.1:{port()}"
    env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
    env.update(MAP_BIND=base.removeprefix("http://"),MAP_CONFIG=str(root/"config.json"),
        MAP_RENDERER="cpu",MAP_PROJECTS_DIR=str(root/"projects"),MAP_AI_ENABLE="0",
        MAP_DISK_TILE_CACHE_MODE="read-write",MAP_DISK_TILE_CACHE_EPOCH="durable-fixture",
        MAP_DISK_TILE_CACHE_DIR=str(root/"png-cache"),MAP_DISK_TILE_CACHE_MAX_MIB="unlimited",
        MAP_DISK_TILE_CACHE_RESERVE_MIB="256",MAP_DISK_TILE_CACHE_TTL_SECS="86400",
        MAP_RASTER_SOURCE_CACHE_DIR=str(root/"raw-cache"),MAP_RASTER_SOURCE_CACHE_EPOCH="raw-fixture",
        MAP_RASTER_SOURCE_CACHE_TTL_SECS="1",MAP_RENDER_MAX_ACTIVE="4",
        MAP_RENDER_MAX_QUEUED="16",MAP_LOG_LEVEL="debug",MAP_LOG_FORMAT="json",
        PATH=str(root/"bin")+os.pathsep+os.environ["PATH"])
    with (root/"server.log").open("a+") as log:
        proc=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(160):
                assert proc.poll() is None
                try:
                    if obj(base,"/healthz")["status"]=="ok":break
                except OSError:pass
                time.sleep(.15)
            else:raise AssertionError("renderer readiness")
            yield base
        except Exception:
            log.seek(0); print(log.read()[-12000:]);raise
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()

with tempfile.TemporaryDirectory() as work:
    r=pathlib.Path(work)
    for folder in ["projects","bin","data"]:(r/folder).mkdir()
    source=r/"data/image.tif"
    def imagery(value):
        raw=r/"input.pgm";raw.write_bytes(b"P5\n16 16\n255\n"+bytes([value])*256)
        new=r/"data/new-image.tif"
        subprocess.run([TRANSLATE,"-q","-of","GTiff","-a_srs","EPSG:4326",
            "-a_ullr","-100","70","100","-70",str(raw),str(new)],check=True)
        os.replace(new,source)
    imagery(80)
    counter=r/"warps"
    gate=r/"warp-gate"
    script=r/"bin/gdalwarp"
    # Slow actual warp only in this test so four simultaneous identical requests
    # yield deterministic overlap. The original GDAL executable receives all args.
    script.write_text(f"#!/usr/bin/env python3\nimport os,sys,time\nfd=os.open({str(counter)!r},os.O_WRONLY|os.O_CREAT|os.O_APPEND,0o600)\nos.write(fd,b'x');os.close(fd);time.sleep(.35)\ndeadline=time.monotonic()+30\nwhile os.path.exists({str(gate)!r}):\n if time.monotonic()>deadline:sys.exit(1)\n time.sleep(.01)\nos.execv({WARP!r},[{WARP!r},*sys.argv[1:]])\n")
    script.chmod(0o700)
    def warps():return counter.stat().st_size if counter.exists() else 0
    (r/"config.json").write_text(json.dumps({"renderer":"cpu","layers":[{"id":"image","title":"Raster","kind":"raster","path":"data/image.tif"}]}))
    with renderer(r) as b:
        created=obj(b,PROJECT,{"title":"Durable return","clone_configured":True})
        cache=stats(b);assert cache["enabled"] and cache["unlimited"] and cache["quota_bytes"] is None,cache
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            result=list(pool.map(lambda _:tile(b),range(4)))
        hit=[row[0] for row in result]
        assert hit.count("MISS")==1 and hit.count("HIT")==3,hit
        original=result[0][2]
        assert all(not row[1] and row[2]==original for row in result)
        assert warps()==1,warps()
        assert rgba(original)[0]==80,rgba(original)
        # Native moved area and cross-scale requests. Expire the original
        # raw window, not the finished bitmap's checked source revision.
        assert tile(b,4,9,8)[0]=="MISS"
        assert tile(b,3,4,4)[0]=="MISS"
        time.sleep(1.2)
        n=warps()
        assert tile(b)==("HIT",None,original) and warps()==n
        # Frontend small saved GET and default saved recovery POST are the
        # same exact cache identity; no request-method/cache-busting key.
        h,data=call(b,PROJECT+"/composite/4/8/8.png?layers=image&renderer=cpu")
        assert h.get("X-Map-Cache")=="HIT" and data==original and warps()==n
        no_op=obj(b,PROJECT,created["active"],"PUT")
        assert no_op["revision"]==created["revision"]
        assert tile(b)==("HIT",None,original) and warps()==n
    with renderer(r) as b:
        assert tile(b)==("HIT",None,original) and warps()==n
        assert stats(b)["project_entries"]==3
        imagery(160)
        status,partial,changed=tile(b)
        assert status=="MISS" and not partial and rgba(changed)[0]==160 and changed!=original
        assert warps()==n+1 and tile(b)==("HIT",None,changed)
        # Actual source disappearance must not return the old complete PNG.
        parked=r/"parked.tif";source.rename(parked)
        try:
            status,partial,_=tile(b)
            assert status=="MISS" and partial=="true"
        finally:parked.rename(source)
        status,partial,restored=tile(b)
        assert status=="MISS" and not partial and rgba(restored)[0]==160
        draft=obj(b,PROJECT)["active"];draft["nodes"][0]["opacity"]=0.5
        revision=obj(b,PROJECT,draft,"PUT")
        assert revision["revision"]!=created["revision"]
        status,partial,painted=tile(b)
        assert status=="MISS" and not partial and painted!=changed and rgba(painted)[3] in (127,128),rgba(painted)
        assert tile(b)==("HIT",None,painted)
        assert stats(b)["project_entries"]==1
        # The slow actual GDAL wrapper makes this cold request overlap a
        # user clear. Its in-flight output may finish, but old generation
        # bytes must not be re-admitted to disk OR the hot RAM tier.
        n=warps()
        gate.touch()
        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
            future=pool.submit(tile,b,4,7,9)
            try:
                for _ in range(500):
                    if warps()>n:break
                    time.sleep(.01)
                else:raise AssertionError("cold source did not begin")
                assert not future.done()
                cleared=obj(b,PROJECT+"/cache/clear",{},"POST")
                assert cleared["complete"] and not future.done(),cleared
            finally:gate.unlink(missing_ok=True)
            raced=future.result(timeout=60)
            assert raced[0]=="MISS" and not raced[1]
        assert stats(b)["project_entries"]==0,"old render must not readmit after clear"
        assert tile(b,4,7,9)[0]=="MISS","old render must not survive in RAM"
    print("DURABLE PNG PASS: 4 concurrent identical XYZ = 1 native warp / 1 MISS + 3 HIT; neighbor→parent→return, raw TTL elapsed, GET=POST, no-op save and restart exact bytes; source replacement/missing, paint change fenced. Original SHA256",digest(original))
