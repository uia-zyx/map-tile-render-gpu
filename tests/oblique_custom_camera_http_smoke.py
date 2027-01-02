"""Actual native 3D PNG endpoint custom angle validation/cache smoke.
Usage: python3 tests/oblique_custom_camera_http_smoke.py BIN OUT
Original synthetic fixture only, no network sources.
"""
import json, math, os, socket, subprocess, sys, time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen
from urllib.error import HTTPError

binary,out=(Path(p).resolve() for p in sys.argv[1:3])
out.mkdir(parents=True,exist_ok=True)
z=17;x=y=2**(z-1);width=2*20037508.342789244/(2**z)
def ll(x,y):return [math.degrees(x/6378137),math.degrees(math.atan(math.sinh(y/6378137)))]
def write(path,value):path.write_text(json.dumps(value),encoding="utf-8")
ring=[ll(a,b) for a,b in [(100,-180),(160,-180),(160,-120),(100,-120),(100,-180)]]
write(out/"scene.geojson",{"type":"FeatureCollection","features":[{"type":"Feature","properties":{"height":30},"geometry":{"type":"Polygon","coordinates":[ring]}}]})
write(out/"config.json",{"renderer":"cpu","view":{"lon":.001,"lat":-.001,"zoom":z},"layers":[{"id":"building","title":"Synthetic building","kind":"geojson","path":"scene.geojson","visible":True,"style":{"fill":[.8,.12,.08,1],"generalize":False,"scene3d":{"role":"building","height_field":"height","source_detail":True}}}]})
with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
env.update(MAP_CONFIG=str(out/"config.json"),MAP_RENDERER="cpu",MAP_OBLIQUE_BACKEND="cpu",MAP_BIND=f"127.0.0.1:{port}",MAP_PROJECTS_DIR=str(out/"projects"),MAP_AI_ENABLE="0",MAP_LOG_LEVEL="info",MAP_DISK_TILE_CACHE_MODE="off",MAP_REQUIRE_HARDWARE_GPU="0")
base=f"http://127.0.0.1:{port}"
with (out/"server.log").open("wb") as log:
    p=subprocess.Popen([str(binary)],cwd=out,env=env,stdout=log,stderr=subprocess.STDOUT)
    try:
        for i in range(600):
            assert p.poll() is None
            try:
                with urlopen(base+"/healthz",timeout=1) as r:
                    if json.load(r)["status"]=="ok":break
            except OSError:pass
            time.sleep(.1)
        else:raise AssertionError("renderer not ready")
        capabilities=json.load(urlopen(base+"/tiles3d/capabilities"))
        assert capabilities["tilt"]==list(range(61)) and capabilities["azimuth"]==list(range(360))
        assert capabilities["camera_angles"]["step_degrees"]==1
        params={"renderer":"raster","lighting":"day","sensor":"none","layers":"building","quality":"performance","dem":"off"}
        url=base+f"/tiles3d/{z}/{x}/{y}.png?"
        def get(tilt,azimuth):
            with urlopen(url+urlencode(dict(params,tilt=tilt,azimuth=azimuth)),timeout=60) as r:
                body=r.read();assert body.startswith(b"\x89PNG\r\n\x1a\n")
                return body,r.headers.get("x-map-3d-cache")
        a,_=get(37,123);b,_=get(37,217);c,_=get(38,123);d,_=get(60,359)
        assert len({a,b,c,d})==4
        repeat,cache=get(37,123);assert repeat==a
        for tilt,azimuth in [(61,0),(1,360),(37.5,123),(-1,0)]:
            try:get(tilt,azimuth)
            except HTTPError as e:assert 400<=e.code<500,(tilt,azimuth,e.code)
            else:raise AssertionError((tilt,azimuth,"must reject invalid angle"))
        for name,data in [("37-123",a),("37-217",b),("38-123",c),("60-359",d)]: (out/f"{name}.png").write_bytes(data)
        print(json.dumps({"custom_angles":True,"distinct_pngs":4,"repeat_byte_equal":True,"cache":cache,"invalid_rejected":True}))
    finally:
        p.terminate();p.wait(timeout=15)
