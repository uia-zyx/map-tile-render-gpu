"""Actual projected Blender CPU render for arbitrary integer angle and bearing.
Usage: python3 tests/blender_custom_camera_smoke.py SCRIPT OUT [BLENDER]
Uses an original synthetic GLB, no user data or network. Requires Pillow.
"""
import json, math, struct, subprocess, sys
from pathlib import Path
from PIL import Image

script,out=(Path(p).resolve() for p in sys.argv[1:3])
out.mkdir(parents=True,exist_ok=True)
blender=Path(sys.argv[3]).resolve() if len(sys.argv)>3 else Path("/usr/bin/blender")
buffer=bytearray();views=[];accessors=[];primitives=[]
def positions(points,material):
    # glTF coordinates x/up/-north; Blender imports x/north/up.
    points=[(x,z,-y) for x,y,z in points]
    offset=len(buffer)
    for vertex in points:buffer.extend(struct.pack("<fff",*vertex))
    views.append({"buffer":0,"byteOffset":offset,"byteLength":len(points)*12,"target":34962})
    accessors.append({"bufferView":len(views)-1,"componentType":5126,"count":len(points),"type":"VEC3","min":[min(p[i] for p in points) for i in range(3)],"max":[max(p[i] for p in points) for i in range(3)]})
    primitives.append({"attributes":{"POSITION":len(accessors)-1},"material":material})
def square(half,z,material):
    p=[(-half,-half,z),(half,-half,z),(half,half,z),(-half,half,z)]
    positions([p[0],p[1],p[2],p[0],p[2],p[3]],material)
square(50,0,0);square(7,20,1)
doc={"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"meshes":[{"primitives":primitives}],"materials":[
 {"name":"Fixture Ground","pbrMetallicRoughness":{"baseColorFactor":[.35,.35,.35,1],"roughnessFactor":1,"metallicFactor":0}},
 {"name":"Fixture Roof","pbrMetallicRoughness":{"baseColorFactor":[.65,.015,.015,1],"roughnessFactor":1,"metallicFactor":0}}],
 "buffers":[{"byteLength":len(buffer)}],"bufferViews":views,"accessors":accessors,"extras":{"rustmapProjectedTile":{"crs":"EPSG:3857","bounds":[-50,-50,50,50],"sourceBounds":[-50,-50,50,50]},"referenceMetres":0}}
metadata=json.dumps(doc,separators=(",",":")).encode();metadata+=b" "*(-len(metadata)%4)
source=out/"camera-fixture.glb"
source.write_bytes(struct.pack("<4sII",b"glTF",2,12+8+len(metadata)+8+len(buffer))+struct.pack("<I4s",len(metadata),b"JSON")+metadata+struct.pack("<I4s",len(buffer),b"BIN\0")+buffer)
def render(tilt,azimuth):
    path=out/f"{tilt}-{azimuth}.png"
    command=[str(blender),"--background","--factory-startup","--threads","2","--python-exit-code","1","--python",str(script),"--","--source",str(source),"--output",str(path),"--engine","cycles","--device","cpu","--size","128","--samples","4","--view","nadir","--no-denoise","--xyz-span","100","--xyz-tilt",str(tilt),"--xyz-azimuth",str(azimuth)]
    with (out/f"{tilt}-{azimuth}.log").open("wb") as log:
        proc=subprocess.run(command,stdout=log,stderr=subprocess.STDOUT,timeout=90,check=False)
    if not 0<=tilt<=60 or not 0<=azimuth<360:
        assert proc.returncode!=0 and not path.exists(),(tilt,azimuth)
        return
    assert proc.returncode==0,(tilt,azimuth)
    metadata=json.loads(Path(str(path)+".json").read_text())
    assert metadata["xyz_projection"]["tilt"]==tilt and metadata["xyz_projection"]["azimuth"]==azimuth,metadata["xyz_projection"]
    image=Image.open(path).convert("RGBA")
    points=[(x,y) for y in range(image.height) for x in range(image.width) if (lambda p:p[3]>200 and p[0]>p[1]*1.45 and p[0]>p[2]*1.45 and p[0]>50)(image.getpixel((x,y)))]
    assert len(points)>20,(tilt,azimuth,len(points))
    return [sum(p[i] for p in points)/len(points) for i in (0,1)]
top=render(0,123);custom=render(37,123);other=render(37,217);render(61,0);render(0,360)
for center,bearing in [(custom,123),(other,217)]:
    theta=math.radians(37);az=math.radians(bearing)
    expected=[-math.sin(az)*20*math.tan(theta)*128/100,math.cos(az)*20*math.tan(theta)*128/100]
    actual=[center[i]-top[i] for i in (0,1)]
    assert all(abs(actual[i]-expected[i])<2 for i in (0,1)),(bearing,actual,expected)
result={"nadir_roof_centroid":top,"tilt37_az123_centroid":custom,"tilt37_az217_centroid":other,"out_of_range_rejected":True,"backend":"Cycles CPU","projection":"ground registered affine"}
(out/"metrics.json").write_text(json.dumps(result,indent=2));print(json.dumps(result))
