"""Real server entry-point regression. Fixture must provide a local saved
raster and real DEM. No external download; test receives prepared data path."""
import hashlib,json,math,os,shutil,socket,subprocess,sys,tempfile,time
from pathlib import Path
from urllib.request import urlopen
from urllib.error import HTTPError
binary,fixture,out=map(lambda x:Path(x).resolve(),sys.argv[1:4]);layer=sys.argv[4]
lon,lat=map(float,sys.argv[5:7]);z=int(sys.argv[7]) if len(sys.argv)>7 else 16
out.mkdir(parents=True,exist_ok=True)
n=1<<z;x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
base=f"http://127.0.0.1:{port}"
with tempfile.TemporaryDirectory(prefix="rustmap-imagery-smoke-") as directory:
    tmp=Path(directory);src=tmp/"fixture";shutil.copytree(fixture,src)
    config=json.loads((src/"config.json").read_text());raster=src/next(c["path"] for c in config["layers"] if c["id"]==layer)
    env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
    env.update(MAP_CONFIG=str(src/"config.json"),MAP_DEM_CONFIG=str(src/"dem-registry.json"),MAP_RENDERER="cpu",MAP_OBLIQUE_BACKEND="cpu",MAP_BIND=f"127.0.0.1:{port}",MAP_AI_ENABLE="0",MAP_PROJECTS_DIR=str(tmp/"projects"),MAP_DISK_TILE_CACHE_MODE="read-write",MAP_DISK_TILE_CACHE_DIR=str(tmp/"cache"),MAP_DISK_TILE_CACHE_EPOCH="imagery-smoke")
    def get(path):
        start=time.monotonic()
        with urlopen(base+path,timeout=100) as response:return response.read(),{k.lower():v for k,v in response.headers.items()},(time.monotonic()-start)*1000
    with (out/"server.log").open("wb") as log:
        proc=subprocess.Popen([str(binary)],cwd=src,env=env,stdout=log,stderr=subprocess.STDOUT)
        try:
            for _ in range(1200):
                assert proc.poll() is None
                try:
                    if json.loads(get("/healthz")[0])["status"]=="ok":break
                except OSError:pass
                time.sleep(.1)
            else:raise AssertionError("server not ready")
            p=f"/tiles3d/{z}/{x}/{y}.png?tilt=45&azimuth=135"
            plain,_,_=get(p); textured,h,cold=get(p+f"&imagery={layer}")
            assert textured!=plain and h["x-map-imagery"]=="georeferenced-raster-drape"
            warm,h,warm_ms=get(p+f"&imagery={layer}");assert warm==textured and h["x-map-3d-cache"]=="hit"
            zero,_,_=get(p+f"&imagery={layer}&imagery_opacity=0");assert zero==plain
            blended,_,_=get(p+f"&imagery={layer}&imagery_opacity=65&imagery_blend=multiply");assert blended not in (plain,textured)
            old=raster.stat();os.utime(raster,ns=(old.st_atime_ns,old.st_mtime_ns+2_000_000_000))
            revised,h,revms=get(p+f"&imagery={layer}");assert revised==textured and h["x-map-3d-cache"]=="rendered"
            live=f"/scene3d/{z}/{x}/{y}/model.glb"
            a=get(live)[0];b=get(live+f"?imagery={layer}")[0]
            def gltf(data):return json.loads(data[20:20+int.from_bytes(data[12:16],"little")])
            ga,gb=gltf(a),gltf(b)
            assert gb["images"] and gb["textures"] and any("TEXCOORD_0" in p["attributes"] for p in gb["meshes"][0]["primitives"])
            def vertex_count(g):return sum(g["accessors"][p["attributes"]["POSITION"]]["count"] for p in g["meshes"][0]["primitives"])
            assert vertex_count(ga)==vertex_count(gb)
            for name,data in [("plain.png",plain),("real-drape.png",textured),("multiply.png",blended),("real-drape.glb",b)]: (out/name).write_bytes(data)
            metrics=dict(cold_ms=cold,warm_ms=warm_ms,revision_ms=revms,source=layer,sha256=hashlib.sha256(textured).hexdigest(),live_vertices=vertex_count(gb),embedded_textures=len(gb["textures"]))
            print(json.dumps(metrics,indent=2));(out/"metrics.json").write_text(json.dumps(metrics,indent=2))
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()
