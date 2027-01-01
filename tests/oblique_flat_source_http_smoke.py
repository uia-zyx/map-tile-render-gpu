"""Actual CPU PNG + Live GLB regression when selected DEM has no measured
facets. All fixture geometry and DEM values are synthetic, local and bounded.
Usage: python tests/oblique_flat_source_http_smoke.py BIN OUT
Requires installed GDAL utilities (as used by native DEM renderer).
"""
import hashlib, json, math, os, socket, subprocess, sys, tempfile, time
from pathlib import Path
from urllib.request import urlopen
from urllib.error import HTTPError

binary, out = (Path(arg).resolve() for arg in sys.argv[1:3])
out.mkdir(parents=True, exist_ok=True)
def write(path, value):
    path.write_text(json.dumps(value), encoding="utf-8")
def sha(data):
    return hashlib.sha256(data).hexdigest()
def polygon(x, y, w, h):
    return {"type":"Polygon", "coordinates":[[[x,y],[x+w,y],[x+w,y+h],[x,y+h],[x,y]]]}
def feature(kind, geom, **tags):
    return {"type":"Feature","properties":{"category":kind,**tags},"geometry":geom}
def line(a,b):
    return {"type":"LineString","coordinates":[a,b]}
def zxy(z,lon,lat):
    n=1<<z
    return z,int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
with socket.socket() as sock:
    sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
base=f"http://127.0.0.1:{port}"
with tempfile.TemporaryDirectory(prefix="rustmap-empty-dem-source-") as directory:
    tmp=Path(directory)
    # Deliberately disjoint valid one-band DEM. Its source has real fixture
    # cells, but the tested tile's globally registered lattice has none.
    subprocess.run(["gdal_create","-q","-of","GTiff","-ot","Float32","-outsize","8","8",
                    "-burn","100","-a_srs","EPSG:4326","-a_ullr","20","20.001","20.001","20",
                    str(tmp/"dem.tif")],check=True)
    subprocess.run(["gdal_create","-q","-of","GTiff","-ot","Byte","-bands","3","-outsize","8","8",
                    "-burn","100","-a_srs","EPSG:4326","-a_ullr","0","0.1","0.1","0",
                    str(tmp/"imagery.tif")],check=True)
    write(tmp/"dem-registry.json",[{"id":"disjoint","title":"Synthetic disjoint DEM",
          "path":"dem.tif","target_epsg":32634,"units":"metres","surface_kind":"dtm"}])
    layers=[]
    def add(id,features,opts,color,minzoom,detail=True):
        write(tmp/(id+".geojson"),{"type":"FeatureCollection","features":features})
        layers.append({"id":id,"title":id,"kind":"geojson","path":id+".geojson",
             "min_zoom":minzoom,"max_zoom":22,"visible":True,
             "style":{"fill":[.6,.5,.4,1],"stroke":[.5,.4,.3,1],"width":1.,
                      "generalize":True,"feature_zoom":{"field":"category","default_range":[21,22],"categories":{}},
                      "scene3d":{"role":"ground","source_detail":detail,"color":color,**opts}}})
    add("structures",[feature("building",polygon(.011,.011,.002,.0016),building="yes",height="80")],
        {"role":"building","fixed_height_m":80},[174,88,41],15)
    add("minor-roads",[feature("residential",line([.009,.013],[.016,.013]),highway="residential",width="5")],
        {"road_appearance":{}},[70,70,70],12)
    add("paths",[feature("footway",line([.009,.009],[.016,.009]),highway="footway",width="2")],
        {"road_appearance":{}},[94,79,64],14)
    add("forest",[feature("forest",polygon(.008,.015,.006,.003))],
        {"assets":{"asset":"forest_mix","placement":"scatter","spacing_m":12,"height_m":10,"seed":1,"min_zoom":15,"detail_zoom":18}},[56,94,58],12)
    add("trees",[feature("tree",{"type":"Point","coordinates":[.014,.011]},natural="tree",height="8")],
        {"role":"tree","assets":{"asset":"oak","placement":"points","spacing_m":12,"height_m":8,"seed":1,"min_zoom":17,"detail_zoom":18}},[58,112,42],17)
    layers.append({"id":"imagery","title":"Synthetic imagery only","kind":"raster","path":"imagery.tif","visible":False})
    write(tmp/"config.json",{"renderer":"cpu","view":{"lon":.012,"lat":.012,"zoom":10},"layers":layers})
    env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
    env.update(MAP_CONFIG=str(tmp/"config.json"),MAP_DEM_CONFIG=str(tmp/"dem-registry.json"),
               MAP_RENDERER="cpu",MAP_OBLIQUE_BACKEND="cpu",MAP_BIND=f"127.0.0.1:{port}",
               MAP_AI_ENABLE="0",MAP_PROJECTS_DIR=str(tmp/"projects"),MAP_LOG_LEVEL="debug",MAP_LOG_FORMAT="json")
    def get(path):
        start=time.monotonic()
        with urlopen(base+path,timeout=100) as response:
            return response.read(),{k.lower():v for k,v in response.headers.items()},(time.monotonic()-start)*1000
    with (out/"server.log").open("wb") as log:
        proc=subprocess.Popen([str(binary)],cwd=tmp,env=env,stdout=log,stderr=subprocess.STDOUT)
        try:
            for _ in range(1200):
                assert proc.poll() is None,"renderer exited"
                try:
                    if json.loads(get("/healthz")[0])["status"]=="ok":break
                except OSError:pass
                time.sleep(.1)
            else:raise AssertionError("renderer readiness")
            _,ordinary_x,ordinary_y=zxy(21,.012,.012)
            ordinary_path=f"/tiles/structures/21/{ordinary_x}/{ordinary_y}.png"
            ordinary=get(ordinary_path)[0]
            (out/"ordinary-2d.png").write_bytes(ordinary)
            metrics=[]
            for z in range(10,14):
                _,x,y=zxy(z,.012,.012)
                prefix=f"/tiles3d/{z}/{x}/{y}.png?quality=high&tilt=45&azimuth=135"
                query=prefix+"&dem=registry:disjoint"
                fallback,h,cold=get(query)
                assert h["x-map-3d-terrain"]=="flat-preview" and h["x-map-3d-terrain-grounding"]=="no-measured-facets",h
                assert h["x-map-3d-terrain-surface"]=="none",h
                flat,_,off_ms=get(prefix+"&dem=off")
                assert fallback==flat,"original source detail differs only because a DEM is unavailable"
                warm,wh,warm_ms=get(query)
                assert warm==fallback and wh["x-map-3d-cache"]=="hit",wh
                (out/f"z{z}-flat-source.png").write_bytes(fallback)
                if z>=11:
                    live=f"/scene3d/{z}/{x}/{y}/model.glb"
                    glb,lh,_=get(live+"?dem=registry:disjoint")
                    assert lh["x-map-3d-terrain-grounding"]=="no-measured-facets"
                    assert glb[:4]==b"glTF" and glb==get(live+"?dem=off")[0]
                    (out/f"z{z}-flat-source.glb").write_bytes(glb)
                try:get(query+"&imagery=imagery")
                except HTTPError as e:assert e.code==422 and b"no measured terrain facets" in e.read()
                else:raise AssertionError("imagery must not drape onto unmeasured flat datum")
                metrics.append({"zoom":z,"sha256":sha(fallback),"cold_ms":cold,"off_ms":off_ms,"repeat_ms":warm_ms,"live_equal":z>=11})
            assert get(ordinary_path)[0]==ordinary,"ordinary 2D render changed while rendering fallback 3D"
            # Exact counts from fresh PNG rendering. Public diagnostics
            # include height/road provenance; each source feature is counted
            # once within this small fixture's logical tile/halo.
            log.flush()
            records=[]
            for row in (out/"server.log").read_text().splitlines():
                try:record=json.loads(row)
                except ValueError:continue
                fields=record.get("fields",{})
                if fields.get("message")=="oblique 3D render" and fields.get("detail_profile")=="flat-vector-preview":
                    assert fields["buildings"]==1 and fields["road_width_tagged"]==2,fields
                    assert fields["trees"]+fields["asset_instances"]==1 and fields["terrain_faces"]==0,fields
                    records.append(fields)
            assert len(records)>=4,records
            write(out/"metrics.json",{"source":"local synthetic regression","tiles":metrics,"ordinary_2d_sha256":sha(ordinary),"flat_render_records":records})
            print(json.dumps(metrics,indent=2))
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()
