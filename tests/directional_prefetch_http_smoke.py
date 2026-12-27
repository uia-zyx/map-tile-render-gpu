"""Native cache and browser test, no external database or user projects."""
import json, os, pathlib, subprocess, sys, tempfile, time, urllib.error, urllib.request, socket
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier
ROOT=pathlib.Path(__file__).resolve().parents[1]
def port():
    with socket.socket() as s:s.bind(("127.0.0.1",0));return s.getsockname()[1]
def get(base,path,body=None,spec=False):
    data=None if body is None else json.dumps(body).encode()
    h={"X-Map-Prefetch":"1"} if spec else {}
    if data is not None:h["Content-Type"]="application/json"
    req=urllib.request.Request(base+path,data=data,headers=h)
    try:
        with urllib.request.urlopen(req,timeout=60) as r:return r.status,r.read(),r.headers
    except urllib.error.HTTPError as e:return e.code,e.read(),e.headers
def boot(binary,folder,active):
    p=port();base=f"http://127.0.0.1:{p}"
    log=open(folder/f"server-{active}.log","w")
    env=dict(os.environ,MAP_RENDERER="cpu",MAP_BIND=f"127.0.0.1:{p}",MAP_CONFIG=str(ROOT/"config.json"),MAP_RENDER_MAX_ACTIVE=str(active),MAP_WEB_DIST=str(ROOT/"web/dist"))
    # Default root map has only configured local GeoJSON. No saved user project
    # or global disk cache is needed for this exact PNG fixture.
    for name in ("MAP_PROJECTS_DIR","MAP_DISK_TILE_CACHE_MODE","MAP_DISK_TILE_CACHE_DIR","MAP_PUBLIC_VIEWER"):env.pop(name,None)
    proc=subprocess.Popen([binary],cwd=ROOT,env=env,stdout=log,stderr=subprocess.STDOUT)
    for _ in range(100):
        if proc.poll() is not None:break
        try:
            if get(base,"/healthz")[0]==200:return proc,base,log
        except OSError:pass
        time.sleep(.1)
    proc.terminate();proc.wait();log.close();raise AssertionError((folder/f"server-{active}.log").read_text())
def stop(proc,log):
    proc.terminate();proc.wait(timeout=10);log.close()
if __name__=="__main__":
    binary=str(pathlib.Path(sys.argv[1]).resolve());browser="--browser" in sys.argv
    with tempfile.TemporaryDirectory(prefix="studio-directional-") as work:
        folder=pathlib.Path(work)
        proc,base,log=boot(binary,folder,2)
        try:
            target="/composite/14/1/1.png?layers=points&renderer=cpu"
            status,png,h=get(base,target,spec=True)
            assert status==200 and h.get("X-Map-Cache")=="MISS" and png.startswith(b"\x89PNG"),(status,png[:200])
            status,next_png,h=get(base,target)
            assert status==200 and next_png==png and h.get("X-Map-Cache")=="HIT"
            draft={"layers":[{"id":"points","style":{"radius":9}}],"renderer":"cpu"}
            assert get(base,"/composite/14/1/1.png",draft,True)[0]==409
            assert get(base,"/composite/4/1/1.png?layers=points",spec=True)[0]==409
            assert get(base,"/composite/14/1/1.png",{"layers":[{"id":"points"}],"fresh":True,"recover_sources":True},True)[0]==409
            stats=json.loads(get(base,"/healthz")[1])["render_admission"]
            assert stats["prefetch_admitted"]==4 and stats["active_prefetch"]==0,stats
            print("DIRECTIONAL HTTP PASS: exact speculative PNG -> visible HIT; draft/fresh/coarse reject",flush=True)
            # Concurrent real HTTP requests: speculation only starts on idle
            # capacity and never takes the sole remaining foreground slot.
            gate=Barrier(9)
            all_layers="forest,water,buildings,roads,contours,points"
            def contest(n):
                gate.wait(timeout=10)
                return get(base,f"/composite/14/100/{100+n}.png?layers={all_layers}&renderer=cpu",spec=n!=0)[0]
            with ThreadPoolExecutor(max_workers=9) as pool:
                results=list(pool.map(contest,range(9)))
            assert results[0]==200 and all(r in (200,429) for r in results[1:]) and 429 in results[1:],results
            stats=json.loads(get(base,"/healthz")[1])["render_admission"]
            assert stats["active_prefetch"]==0 and stats["queued_interactive"]==0 and stats["prefetch_skipped"]>0,stats
            print("DIRECTIONAL HTTP PASS: foreground 200 under speculative burst, skipped",results[1:].count(429),flush=True)
            if browser:subprocess.run(["node",str(ROOT/"tests/directional_prefetch_browser_smoke.mjs"),base],check=True,timeout=100)
        finally:stop(proc,log)
        proc,base,log=boot(binary,folder,1)
        try:
            status,b,_=get(base,"/composite/14/1/1.png?layers=points",spec=True)
            assert status==429 and json.loads(b)["code"]=="prefetch_busy",(status,b)
            assert get(base,"/composite/14/1/1.png?layers=points")[0]==200
            stats=json.loads(get(base,"/healthz")[1])["render_admission"]
            assert stats["prefetch_admitted"]==0 and stats["prefetch_skipped"]==1,stats
            print("DIRECTIONAL HTTP PASS: single slot remains exclusively foreground",flush=True)
        finally:stop(proc,log)
