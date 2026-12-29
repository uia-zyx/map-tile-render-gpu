"""Synthetic wire fixture only. No timing claims."""
import hashlib,json,math,struct,sys,time
from pathlib import Path
p=Path(sys.argv[1]);p.mkdir(exist_ok=True,parents=True)
for k in range(5):
    rows=[]
    for i in range(125):
        x=37.61+(i%11)*.001+k*.0001;y=54.18+(i//11)*.001
        b=(x,y,x+.0002,y+.0003)
        f={'type':'Feature','geometry':{'type':'LineString','coordinates':[[x,y],[b[2],b[3]]]},'properties':{'id':i,'nested':{'bool':i%2==0,'null':None,'text':'Лес'},'value':float(i)/3,'empty':[],'tag':'long repeating value' if k%2 else 123}}
        j=json.dumps(f,ensure_ascii=False,separators=(',',':')).encode()
        # Original native EWKB preserved as opaque proof bytes here.
        w=struct.pack('<BIIdddd',1,2,2,x,y,b[2],b[3])
        rows.append((b,j,w))
    rows.sort()
    body=struct.pack('<QBBBBI',int(time.time()*1000),1,3,12,1,len(rows))
    records=b'';off=8+52*len(rows)
    for b,j,w in rows:
        body+=struct.pack('<4d4I4B',*b,off,len(j),off+len(j),len(w),1,0,0,0)
        records+=j+w;off+=len(j)+len(w)
    data=body+records
    name=hashlib.sha256(str(k).encode()).hexdigest()+'.'+('0'*64)+'.managed.bin'
    tag=hashlib.sha256(struct.pack('<Q',len(name))+name.encode()+data).digest()
    (p/name).write_bytes(tag+data)
