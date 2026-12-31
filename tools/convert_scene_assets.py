#!/usr/bin/env python3
"""Offline deterministic conversion of selected CC0 Kenney mesh sources.
Input files are already downloaded and SHA-256 verified; never fetch URLs.
Output is compact Z-up mesh with baked material color and quantized vertices.
"""
import hashlib,io,json,math,struct,sys,zipfile
from pathlib import Path
from PIL import Image

ROOT=Path(__file__).resolve().parents[1]
OUT=ROOT/'src/engine/scene_assets'
D=Path(sys.argv[1])
def sha(b):return hashlib.sha256(b).hexdigest()
def require_hash(b,expected):
    if sha(b)!=expected:raise ValueError("unapproved source hash: "+sha(b))

def parse_obj(z,name):
    prefix='Models/OBJ format/'
    raw=z.read(prefix+name+'.obj');mtl=z.read(prefix+name+'.mtl')
    colors={};key=None
    for line in mtl.decode('utf8').splitlines():
        p=line.split()
        if p and p[0]=='newmtl':key=p[1]
        elif p and p[0]=='Kd':
            # Kenney's stylized mint/trunk palette is retinted for natural GIS.
            color=tuple(round(max(0,min(1,float(v)))*255) for v in p[1:4])
            if key and any(v in key.lower() for v in ('leaf','grass','green','plant')):color=(83,128,64)
            if key and any(v in key.lower() for v in ('wood','bark','trunk')):color=(112,84,53)
            colors[key]=color
    verts=[];faces=[];key=None
    for line in raw.decode('utf8').splitlines():
        p=line.split('#')[0].split()
        if not p:continue
        if p[0]=='v':x,y,zv=map(float,p[1:4]);verts.append((x,-zv,y))
        elif p[0]=='usemtl':key=p[1]
        elif p[0]=='f':
            f=[int(v.split('/')[0])-1 for v in p[1:]]
            assert min(f)>=0 and max(f)<len(verts)
            for i in range(1,len(f)-1):faces.append((f[0],f[i],f[i+1],colors.get(key,(96,124,75))))
    return verts,faces,{'original_obj_sha256':sha(raw),'original_mtl_sha256':sha(mtl),'source_member':prefix+name+'.obj'}

def parse_glb(raw):
    magic,version,length=struct.unpack_from('<4sII',raw)
    assert magic==b'glTF' and version==2 and length==len(raw)
    n,kind=struct.unpack_from('<II',raw,12);assert kind==0x4e4f534a
    doc=json.loads(raw[20:20+n]);size,kind=struct.unpack_from('<II',raw,20+n);assert kind==0x004e4942
    buf=raw[28+n:28+n+size]
    def view(index):
        v=doc['bufferViews'][index];assert v['buffer']==0
        pos=v.get('byteOffset',0);return buf[pos:pos+v['byteLength']]
    def accessor(index):
        v=doc['accessors'][index];assert 'sparse' not in v
        fmt={5121:'B',5123:'H',5125:'I',5126:'f'}[v['componentType']]
        n={'SCALAR':1,'VEC2':2,'VEC3':3,'VEC4':4}[v['type']]
        fmt='<'+fmt*n;b=view(v['bufferView']);stride=doc['bufferViews'][v['bufferView']].get('byteStride',struct.calcsize(fmt))
        return [struct.unpack_from(fmt,b,v.get('byteOffset',0)+i*stride) for i in range(v['count'])]
    imgs=[Image.open(io.BytesIO(view(im['bufferView']))).convert('RGB') for im in doc['images']]
    verts=[];faces=[]
    for node in doc['nodes']:
        assert not any(k in node for k in ('rotation','scale','matrix','children')),'unexpected node transform'
        if 'mesh' not in node:continue
        tx,ty,tz=node.get('translation',(0,0,0))
        for prim in doc['meshes'][node['mesh']]['primitives']:
            assert prim.get('mode',4)==4
            pos=accessor(prim['attributes']['POSITION']);uv=accessor(prim['attributes']['TEXCOORD_0'])
            idx=[v[0] for v in accessor(prim['indices'])];assert len(idx)%3==0
            mat=doc['materials'][prim['material']]['pbrMetallicRoughness'];assert 'extensions' not in mat['baseColorTexture']
            image=imgs[doc['textures'][mat['baseColorTexture']['index']]['source']]
            base=len(verts);verts.extend((x+tx,-(z+tz),y+ty) for x,y,z in pos)
            for i in range(0,len(idx),3):
                f=idx[i:i+3];u,v=[sum(uv[j][k] for j in f)/3 for k in (0,1)]
                color=image.getpixel((min(image.width-1,max(0,int(u*image.width))),min(image.height-1,max(0,int(v*image.height)))))
                # Bake palette texture to RGB. No external runtime texture reads.
                faces.append((base+f[0],base+f[1],base+f[2],color))
    return verts,faces

def normalize(name,verts,faces):
    lo=[min(p[i] for p in verts) for i in range(3)];hi=[max(p[i] for p in verts) for i in range(3)]
    h=hi[2]-lo[2];assert h>0
    center=[(hi[0]+lo[0])/2,(hi[1]+lo[1])/2,lo[2]]
    # Merge repeated positions, quantize to 1/4096 of normalized height.
    pool=[];ids={};mapping=[]
    for v in verts:
        p=tuple(round((v[i]-center[i])*4096/h) for i in range(3))
        assert all(-32768<=x<=32767 for x in p)
        if p not in ids:ids[p]=len(pool);pool.append(p)
        mapping.append(ids[p])
    palette=[];colors={};out=[]
    for a,b,c,color in faces:
        a,b,c=mapping[a],mapping[b],mapping[c]
        if len({a,b,c})<3:continue
        if color not in colors:colors[color]=len(palette);palette.append(color)
        out.append([a,b,c,colors[color]])
    assert len(pool)<10000 and 3<len(out)<10000
    return {'id':name,'vertices':pool,'faces':out,'colors':palette}

def write_model(m):
    p=OUT/(m['id']+'.json');p.write_text(json.dumps(m,separators=(',',':'))+'\n')
    print(m['id'],len(m['vertices']),len(m['faces']),len(m['colors']),p.stat().st_size)
    return {'vertices':len(m['vertices']),'triangles':len(m['faces']),'generated_sha256':sha(p.read_bytes())}

nature=D/'nature-mirror.zip';require_hash(nature.read_bytes(),'fa7974a0d342bfe63c38664ba9f8ec1a4aab8ea25f099bdc56870e33588c4d9d')
provenance=[]
with zipfile.ZipFile(nature) as z:
    license=z.read('License.txt');assert b'Creative Commons Zero, CC0' in license
    (OUT/'nature-license.md').write_text(license.decode().strip()+'\n')
    for name,objname in [('oak','tree_oak'),('pine','tree_pineTallA'),('broadleaf','tree_default_dark'),('bush','plant_bushDetailed'),('grass','grass'),('grass_leaves','grass_leafs')]:
        v,f,s=parse_obj(z,objname);m=normalize(name,v,f)
        provenance.append({'id':name,'creator':'Kenney','license':'CC0-1.0','official_page':'https://kenney.nl/assets/nature-kit','download':'https://github.com/WaviestSun/atelier-packs/releases/download/packs-2/kenney_nature-kit.zip','archive_sha256':sha(nature.read_bytes()),**s,**write_model(m)})
mirror_commit='77343cac874f06b73d16ad0063339df7c9ca254c'
for name,pack,file in [('sedan','kenney-car-kit','sedan.glb'),('van','kenney-car-kit','van.glb'),('house_a','kenney-city-kit-suburban','building_type_a.glb'),('house_b','kenney-city-kit-suburban','building_type_e.glb'),('streetlight','kenney-city-kit-roads','light_curved.glb')]:
    raw=(D/file).read_bytes();manifest_raw=(D/(pack+'.json')).read_bytes();manifest=json.loads(manifest_raw)
    assert manifest['license']=='CC0' and manifest['creator']=='Kenney'
    entry=next(f for f in manifest['files'] if f.get('fileName')==file and f.get('role')=='Mesh')
    require_hash(raw,entry['sha256']);v,f=parse_glb(raw);m=normalize(name,v,f)
    provenance.append({'id':name,'creator':'Kenney','license':'CC0-1.0','official_page':manifest['website'],'download':'https://github.com/Papyszoo/CC0-Public-Domain-Models/blob/'+mirror_commit+'/'+entry['path'],'manifest':'https://github.com/Papyszoo/CC0-Public-Domain-Models/blob/'+mirror_commit+'/packs/'+pack+'/store-manifest.json','manifest_sha256':sha(manifest_raw),'original_sha256':sha(raw),**write_model(m)})
(OUT/'provenance.json').write_text(json.dumps({'description':'Original licensed shapes; normalized height, baked colors, no runtime downloads; vegetation palette muted','assets':provenance},indent=2)+'\n')
