"""Packaged local Blender job smoke: real geometry, CPU Cycles, no operator token.
Run against an isolated localhost RustMap demo with Blender enabled.
"""
import hashlib,json,math,secrets,struct,sys,time
from urllib.request import Request,urlopen
from urllib.error import HTTPError

base=sys.argv[1].rstrip("/")
scope="blender-ci-"+secrets.token_hex(4)
other="blender-other-"+secrets.token_hex(4)
def call(path,method="GET",body=None,headers=None):
    h={"Origin":base} if method=="POST" else {}
    if body is not None:h["Content-Type"]="application/json"
    h.update(headers or {})
    req=Request(base+path,method=method,headers=h,data=None if body is None else json.dumps(body).encode())
    try:r=urlopen(req,timeout=140)
    except HTTPError as e:r=e
    with r:return r.status,r.read(),r.headers
def expect(path,method="GET",body=None,headers=None,status=200):
    code,raw,h=call(path,method,body,headers);assert code==status,(path,code,raw[:200]);return raw,h
def state(path):
    raw,_=expect(path);return json.loads(raw)
def await_state(path,desired,seconds=140):
    until=time.monotonic()+seconds
    while time.monotonic()<until:
        v=state(path)
        if v["state"] in desired:return v
        assert v["state"] not in ("failed","cancelled","rendered"),v
        time.sleep(.2)
    raise AssertionError("Blender job deadline")
health=json.loads(expect("/healthz")[0]);assert health["status"]=="ok"
for k in (scope,other):
    expect("/api/projects/"+k,"POST",{"title":"Disposable Blender smoke","clone_configured":True})
project="/api/projects/"+scope
prefix=project+"/blender"
cap=json.loads(expect(prefix+"/capabilities")[0])
assert cap["available"] and cap["xyz"] and cap["default_engine"]=="cycles" and not cap["native_default_unchanged"] and not cap["physical_gpu_verified"],cap
assert cap["default_device"]=="cpu",cap
assert not cap.get("operator_token_required",False),cap
view=health["view"];z=17;n=1<<z
x=int((view["lon"]+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(view["lat"])))/math.pi)/2*n)
# The bundled demo supplies these explicit buildings and forest polygons.
layers=["forest","buildings"]
req={"id":secrets.token_hex(16),"z":z,"x":x,"y":y,"layers":layers,
     "engine":"cycles","device":"cpu","denoise":False,"view":"nadir",
     "size":128,"samples":4,"fallback_height":10}
expect(prefix+"/jobs","POST",{**req,"source_path":"/tmp/forbidden"},status=422)
expect(prefix+"/jobs","POST",req,{"Origin":"https://evil.example"},status=403)
expect(prefix+"/jobs","POST",req,{"X-Forwarded-For":"127.0.0.1"},status=403)
expect(prefix+"/jobs","POST",req,{"Host":"evil.example"},status=403)
expect(prefix+"/jobs","POST",req,status=202)
path=prefix+"/jobs/"+req["id"]
result=await_state(path,{"rendered"});meta=result["metadata"];r=meta["render"]
assert r["device"]["selection"]=="cpu" and r["source_faces"]>0 and r["size"]==128
png,h=expect(path+"/image");assert h["Content-Type"].startswith("image/png")
assert png[:8]==b"\x89PNG\r\n\x1a\n" and struct.unpack(">II",png[16:24])==(128,128)
glb,_=expect(f"{project}/scene3d/{z}/{x}/{y}/model.glb?fallback_height=10&layers=forest%2Cbuildings")
assert hashlib.sha256(glb).hexdigest()==meta["source_sha256"]
otherpath="/api/projects/"+other+"/blender/jobs/"+req["id"]
expect(otherpath,status=404);expect(otherpath+"/image",status=404);expect(otherpath+"/cancel","POST",status=404)
# Actual long external job must be cancellable, no published partial PNG.
slow={**req,"id":secrets.token_hex(16),"size":1024,"samples":512}
expect(prefix+"/jobs","POST",slow,status=202)
slowpath=prefix+"/jobs/"+slow["id"];await_state(slowpath,{"rendering"})
expect(slowpath+"/cancel","POST",status=202);await_state(slowpath,{"cancelled"})
expect(slowpath+"/image",status=404)
# The normal saved-project map URL must now dispatch to the packaged
# Blender, not to the opt-in preview. Test cache identity and explicit native.
xyz=f"{project}/tiles3d/{z}/{x}/{y}.png"
q="?layers=forest%2Cbuildings&tilt=0&quality=performance&blender_samples=4"
def xyz_png(path,backend="blender-cycles",cache=None):
    body,hh=expect(path);assert hh["Content-Type"].startswith("image/png")
    assert body[:8]==b"\x89PNG\r\n\x1a\n" and struct.unpack(">II",body[16:24])==(256,256)
    assert hh["X-Map-3D-Backend"]==backend,(path,dict(hh))
    if backend.startswith("blender"):
        assert hh["X-Map-3D-Projection"]=="EPSG:3857-ground-registered-affine",dict(hh)
        assert hh["X-Map-3D-Device"]=="cpu",dict(hh)
    if cache:assert hh["X-Map-3D-Cache"]==cache,(path,dict(hh))
    return body
left=xyz_png(xyz+q,cache="rendered")
assert xyz_png(xyz+q,cache="hit")==left
# Adjacent coordinates, not two crops of one bounding-box-fitted preview.
xyz_png(f"{project}/tiles3d/{z}/{x+1}/{y}.png"+q,cache="rendered")
assert xyz_png(xyz+q+"&sensor=mono",cache="rendered")!=left
xyz_png(xyz+q+"&renderer=raster",backend="cpu-reference")
expect(xyz+q+"&blender_device=unknown",status=400)
expect(xyz+q,headers={"Host":"evil.example"},status=403)
print(json.dumps({"blender":r["blender"],"cpu_faces":r["source_faces"],"seconds":r["render_seconds"],"exact_glb":True,"cancelled_unpublished":True,"no_token":True,"default_xyz":True,"adjacent_xyz":True,"cache_repeat":True,"mono":True,"native_explicit":True}))
