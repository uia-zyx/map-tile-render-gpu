"""Real cache lifecycle: fresh/cold/warm, actual GDAL, restart, project revision,
scope clear, partial and strict errors, optional write-only, browser settings."""
import contextlib, json, os, pathlib, shutil, socket, subprocess, sys, tempfile, time
from urllib.request import Request, urlopen
from urllib.error import HTTPError

ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(sys.argv[1]).resolve()
EVIDENCE=pathlib.Path(sys.argv[2]).resolve() if len(sys.argv)>2 else None
WARP=shutil.which("gdalwarp")
TRANSLATE=shutil.which("gdal_translate")
assert WARP and TRANSLATE

def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        return sock.getsockname()[1]

def call(base,path,method="GET",body=None,code=200):
    req=Request(base+path,method=method,headers={"Content-Type":"application/json"},
        data=json.dumps(body).encode() if body is not None else None)
    try:
        with urlopen(req,timeout=60) as res:status,h,data=res.status,res.headers,res.read()
    except HTTPError as e:status,h,data=e.code,e.headers,e.read()
    assert status==code,(path,status,data[:400])
    return h,data

def obj(base,path,method="GET",body=None):
    return json.loads(call(base,path,method,body)[1])

@contextlib.contextmanager
def renderer(root,mode="read-write",epoch="source-v1",l1="1"):
    port=free_port()
    base=f"http://127.0.0.1:{port}"
    env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
    env.update(PATH=str(root/"bin")+os.pathsep+os.environ["PATH"],
        MAP_BIND=f"127.0.0.1:{port}",MAP_CONFIG=str(root/"config.json"),
        MAP_RENDERER="cpu",MAP_AI_ENABLE="0",MAP_PROJECTS_DIR=str(root/"projects"),
        MAP_PATTERNS_DIR=str(root/"patterns"),MAP_WEB_DIST=str(ROOT/"web/dist"),
        MAP_DISK_TILE_CACHE_MODE=mode,MAP_DISK_TILE_CACHE_EPOCH=epoch,MAP_DISK_TILE_CACHE_L1=l1,
        MAP_DISK_TILE_CACHE_DIR=str(root/"projects"/".tile-cache-v1"),
        MAP_DISK_TILE_CACHE_MAX_MIB="16",MAP_DISK_TILE_CACHE_TTL_SECS="180",
        MAP_DISK_BAD_DSN=f"host=127.0.0.1 port={free_port()} dbname=missing user=reader connect_timeout=1")
    # Keep the absent source address stable across process restarts.
    env["MAP_DISK_BAD_DSN"]=(root/"bad-dsn").read_text()
    with (root/"server.log").open("a+") as log:
        proc=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(160):
                assert proc.poll() is None,(root/"server.log").read_text()[-4000:]
                try:
                    if obj(base,"/healthz")["status"]=="ok":break
                except OSError:pass
                time.sleep(.15)
            else:raise AssertionError("renderer readiness")
            yield base
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()

def project(slug):return "/api/projects/"+slug
def tile(slug):return project(slug)+"/composite/2/1/1.png?layers=relief&renderer=cpu"
def stats(b,slug):return obj(b,project(slug)+"/healthz")["disk_tile_cache"]
def timed(b,url,want):
    t=time.perf_counter();h,data=call(b,url)
    assert h.get("X-Map-Cache")==want,(url,h)
    assert data.startswith(b"\x89PNG\r\n\x1a\n")
    return data,round((time.perf_counter()-t)*1000,3)

with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d);(root/"projects").mkdir();(root/"bin").mkdir()
    (root/"raster.pgm").write_bytes(b"P5\n4 4\n255\n"+bytes([140])*16)
    subprocess.run([TRANSLATE,"-q","-of","GTiff","-a_srs","EPSG:4326",
        "-a_ullr","-20","20","20","-20",str(root/"raster.pgm"),str(root/"raster.tif")],check=True)
    (root/"bad-dsn").write_text(f"host=127.0.0.1 port={free_port()} dbname=missing user=reader connect_timeout=1")
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","layers":[
        {"id":"relief","title":"Raster","kind":"raster","path":"raster.tif"},
        {"id":"broken","title":"Unavailable","kind":"postgis","dsn_env":"MAP_DISK_BAD_DSN","table":"public.missing","geometry_column":"geom"}]}))
    counter=root/"warps"
    script=root/"bin"/"gdalwarp"
    script.write_text(f"#!/usr/bin/env python3\nimport os,sys\n"
        f"fd=os.open({str(counter)!r},os.O_WRONLY|os.O_CREAT|os.O_APPEND,0o600)\n"
        f"os.write(fd,b'x');os.close(fd);os.execv({WARP!r},[{WARP!r},*sys.argv[1:]])\n")
    script.chmod(0o700)
    def warps():return counter.stat().st_size if counter.exists() else 0
    with renderer(root) as b:
        a=obj(b,project("cache-a"),"POST",{"title":"Disk cache A"})
        obj(b,project("cache-b"),"POST",{"title":"Disk cache B"})
        assert a["revision"]
        assert stats(b,"cache-a")["enabled"],stats(b,"cache-a")
        cold,ms_cold=timed(b,tile("cache-a"),"MISS")
        assert warps()==1
        warm,ms_warm=timed(b,tile("cache-a"),"HIT")
        assert warm==cold and warps()==1
        assert stats(b,"cache-a")["l1_enabled"] and stats(b,"cache-a")["l1_hits"]>=1
        assert stats(b,"cache-a")["project_entries"]==1
        timed(b,tile("cache-b"),"MISS")
        assert warps()==2,"distinct projects must not share entries"
        path=project("cache-a")+"/composite/2/1/1.png"
        bad={"layers":[{"id":"relief"},{"id":"broken"}],"renderer":"cpu","recover_sources":True}
        header,partial=call(b,path,"POST",bad)
        assert header.get("X-Map-Partial")=="true" and partial.startswith(b"\x89PNG")
        assert stats(b,"cache-a")["project_entries"]==1,"partial must not be stored"
        h,body=call(b,path+"?layers=relief,broken&renderer=cpu",code=503)
        problem=json.loads(body)
        assert problem["code"]=="connection_unavailable" and problem["layer_id"]=="broken" and problem["stage"]=="source" and problem["retryable"] is True,problem
        assert problem["request_id"]==int(h["X-Map-Request-Id"]) and h["Cache-Control"]=="no-store"
        assert not h.get("X-Map-Partial") and not h.get("X-Map-Cache") and problem["omitted_sources"]==[]
        assert stats(b,"cache-a")["project_entries"]==1,"strict failure must not be stored"
        h,body=call(b,path,"POST",{"layers":[{"id":"relief"}],"renderer":"cpu","recover_sources":True,"fresh":True})
        assert h.get("X-Map-Cache")=="MISS" and body==cold
        assert stats(b,"cache-a")["project_entries"]==1
        # Integration: a fresh read of a missing raster must omit the source,
        # invalidate the previously complete disk PNG, and never cache partial.
        raster=root/"raster.tif"; parked=root/"parked.tif"; raster.rename(parked)
        try:
            refresh={"layers":[{"id":"relief"}],"renderer":"cpu","recover_sources":True,"fresh":True}
            h,p=call(b,path,"POST",refresh)
            assert h.get("X-Map-Partial")=="true" and p.startswith(b"\x89PNG")
            report=obj(b,project("cache-a")+"/diagnostics/"+h["X-Map-Diagnostic"])
            assert report["all_failed"] and report["issues"][0]["code"]=="raster_unavailable"
            assert stats(b,"cache-a")["project_entries"]==0
            h,body=call(b,tile("cache-a"),code=503)
            problem=json.loads(body)
            assert problem["code"]=="raster_unavailable" and problem["layer_id"]=="relief" and problem["stage"]=="raster_source" and problem["retryable"] is True,problem
            assert problem["request_id"]==int(h["X-Map-Request-Id"]) and h["Cache-Control"]=="no-store"
            assert not h.get("X-Map-Partial") and not h.get("X-Map-Cache") and problem["omitted_sources"]==[]
            assert stats(b,"cache-a")["project_entries"]==0,"strict unavailable raster must not be stored"
        finally:raster=parked.rename(raster)
        h,body=call(b,path,"POST",refresh)
        assert not h.get("X-Map-Partial") and body==cold and stats(b,"cache-a")["project_entries"]==1
    n=warps()
    with renderer(root) as b:
        actual,ms_restart=timed(b,tile("cache-a"),"HIT")
        assert actual==cold and warps()==n,"restart must avoid native GDAL"
        assert stats(b,"cache-a")["l1_promotions"]>=1
        assert stats(b,"cache-a")["l1_hits"]==0,"first read after restart must load disk, not RAM"
        assert timed(b,tile("cache-a"),"HIT")[0]==actual and stats(b,"cache-a")["l1_hits"]>=1
        timed(b,tile("cache-b"),"HIT");assert warps()==n
        result=obj(b,project("cache-a")+"/cache/clear","POST",{})
        assert result=={"removed":1,"failed":0,"complete":True},result
        assert stats(b,"cache-a")["project_entries"]==0
        timed(b,tile("cache-b"),"HIT");assert warps()==n
        timed(b,tile("cache-a"),"MISS");assert warps()==n+1
        draft=obj(b,project("cache-a"))["active"]; draft["title"]="Changed revision"
        obj(b,project("cache-a"),"PUT",draft)
        assert stats(b,"cache-a")["project_entries"]==0
        timed(b,tile("cache-a"),"MISS");assert warps()==n+2
        if EVIDENCE:
            subprocess.run(["node",str(ROOT/"tests/disk_tile_cache_browser_smoke.mjs"),b,str(EVIDENCE)],check=True)
            assert stats(b,"cache-a")["project_entries"]==0
    n=warps()
    with renderer(root,"write") as b:
        assert stats(b,"cache-a")["mode"]=="write" and not stats(b,"cache-a")["l1_enabled"]
        timed(b,tile("cache-a"),"MISS");timed(b,tile("cache-a"),"MISS")
        assert warps()==n+2,"write-only must bypass RAM and disk reads, including raster source"
    n=warps()
    with renderer(root,"read-write","source-v2") as b:
        timed(b,tile("cache-a"),"MISS")
        assert warps()==n+1,"operator source epoch must rotate namespace"
    n=warps()
    with renderer(root,"read-write","source-v2",l1="0") as b:
        assert not stats(b,"cache-a")["l1_enabled"]
        assert timed(b,tile("cache-a"),"HIT")[0]==timed(b,tile("cache-a"),"HIT")[0]
        assert stats(b,"cache-a")["l1_hits"]==0 and stats(b,"cache-a")["l1_promotions"]==0 and warps()==n
    print(f"DISK TILE CACHE PASS: actual cold {ms_cold}ms, warm {ms_warm}ms, restart {ms_restart}ms; bytes exact; GDAL avoided; partial/strict, revision clear, project isolation, live write-only and epoch")
