"""Run: blender -b --factory-startup --python-exit-code 1 --python this.py -- MODULE_DIR
Tests real DEM height sampling and global-grid continuity (Blender Python).
"""
import sys, os, struct, tempfile, json
from pathlib import Path
import bpy
from mathutils import Matrix
import numpy as np
sys.path.insert(0,sys.argv[sys.argv.index('--')+1])
from weather_volume import _terrain_height_image, source_reference, add_weather

def fixture(path, shift=0, marked=True):
    # Identical world DEM in both views; physical height 1100..1300 relative
    # to source reference -1000. High roof is NOT a terrain reference.
    a=[(-1000,1100,1000),(1000,1300,1000),(1000,1300,-1000),(-1000,1100,1000),(1000,1300,-1000),(-1000,1100,-1000)]
    roof=[(-200,2000,200),(200,2000,200),(200,2000,-200)]
    arr=np.array(a+roof,dtype='<f4');arr[:,0]-=shift
    b=arr.tobytes();g={'asset':{'version':'2.0'},'scene':0,'scenes':[{'nodes':[0]}],'nodes':[{'mesh':0}],'meshes':[{'primitives':[{'attributes':{'POSITION':0},'material':0},{'attributes':{'POSITION':1},'material':1}]}], 'materials':[{'extras':{'rustmapFogGround':marked}},{}], 'bufferViews':[{'buffer':0,'byteOffset':0,'byteLength':72},{'buffer':0,'byteOffset':72,'byteLength':36}], 'buffers':[{'byteLength':len(b)}], 'accessors':[{'bufferView':0,'componentType':5126,'type':'VEC3','count':6},{'bufferView':1,'componentType':5126,'type':'VEC3','count':3}], 'extras':{'referenceMetres':-1000.,'rustmapProjectedTile':{'crs':'EPSG:3857','bounds':[shift-128,-128,shift+128,128],'sourceBounds':[-1000,-1000,1000,1000]}}}
    head=json.dumps(g,separators=(',',':')).encode();head+=b' '*(-len(head)%4);Path(path).write_bytes(struct.pack('<4sIIII',b'glTF',2,20+len(head)+8+len(b),len(head),0x4e4f534a)+head+struct.pack('<II',len(b),0x004e4942)+b)

def sample(path):
    origin,scale,ref,g,offset=source_reference(path,with_metadata=True)
    t,report=_terrain_height_image(path,origin,scale,256,g,offset)
    if t is None:return t,report
    img,x0,y0,step,nx,ny,lo,dz=t
    data=np.array(img.pixels[:]).reshape(ny,nx,4)
    ix=int(round((0-origin[0]-x0)/step));iy=int(round((0-origin[1]-y0)/step))
    assert data[iy,ix,1]>.99
    return lo+float(data[iy,ix,0])*dz, report

with tempfile.TemporaryDirectory() as d:
    a,b,c=[Path(d)/n for n in ('a.glb','b.glb','flat.glb')]
    fixture(a);fixture(b,128);fixture(c,marked=False)
    z1,r1=sample(a);z2,r2=sample(b);none,flat=sample(c)
    assert abs(z1-1200)<.01 and abs(z2-z1)<.01,(z1,z2)
    assert r1['ground_range_m']==[1100.,1300.] and r2['ground_range_m']==[1100.,1300.],(r1,r2)
    assert none is None and flat['grounding']=='flat_synthetic_reference_no_dem',flat
    scene=bpy.context.scene;bpy.ops.object.camera_add();camera=bpy.context.object
    scene.render.engine='CYCLES'; scene.camera=camera
    fog=add_weather(scene,camera,a,Matrix.Identity(4),256,(-.5,-.4,.6),0,'fog',70,'auto',2,0,50,80,40)
    assert fog['fog']['grounding']=='source_dem_facets' and fog['height_ranges_m'][0]==[1092.5,1350.],fog
    cloud=add_weather(scene,camera,a,Matrix.Identity(4),256,(-.5,-.4,.6),0,'cloudy',70,'cumulus',2,0,50,80,40)
    assert cloud['height_ranges_m'][0]==[1650.,4300.],cloud
    print(json.dumps({'dem_height_at_overlap_m':z1,'shifted_at_overlap_m':z2,'fog':fog,'cloud':cloud},indent=2))
