"""Immutable full-feature vector archive, not MBTiles or an online query cache.
SQLite R-tree indexes complete features; archive never stores clipped tile fragments.
Only the private server writes a staging file; normal readers are immutable/read-only.
"""
import base64, json, math, os, shutil, sqlite3, sys, time
from pathlib import Path

FORMAT="rustmap-full-vector-v1"
MAX_ROW=24*1024*1024
MAX_REPLY=32*1024*1024
MAX_FEATURES=20000
TYPES={"Point","MultiPoint","LineString","MultiLineString","Polygon","MultiPolygon","GeometryCollection"}
def require(ok, message):
    if not ok: raise ValueError(message)
def read_line():
    line=sys.stdin.buffer.readline(MAX_ROW+1)
    require(line and len(line)<=MAX_ROW,"row too large or truncated")
    return json.loads(line)
def bounds_geometry(geometry):
    require(isinstance(geometry,dict) and geometry.get("type") in TYPES,"unsupported geometry")
    b=[math.inf,math.inf,-math.inf,-math.inf]
    def coord(v, depth):
        require(depth<=16 and isinstance(v,list),"invalid coordinates")
        if len(v)==2 and all(type(n) in (float,int) for n in v):
            x,y=v;require(math.isfinite(x) and math.isfinite(y) and abs(x)<=180 and abs(y)<=90,"invalid world coordinate")
            b[0]=min(b[0],x);b[1]=min(b[1],y);b[2]=max(b[2],x);b[3]=max(b[3],y)
        else:
            for n in v: coord(n,depth+1)
    def visit(g,depth):
        require(depth<=16 and g.get("type") in TYPES,"invalid geometry")
        if g["type"]=="GeometryCollection":
            for child in g["geometries"]:visit(child,depth+1)
        else:coord(g["coordinates"],depth)
    visit(geometry,0)
    require(all(math.isfinite(v) for v in b),"empty geometry")
    return b
def write(path):
    head=read_line(); limit=head["max_bytes"]; reserve=head["reserve_bytes"]; layers=head["layers"]
    require(type(limit)==int and type(reserve)==int and limit>0 and reserve>=0 and layers,"invalid header")
    db=sqlite3.connect(path)
    db.executescript("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL; CREATE TABLE metadata(key TEXT PRIMARY KEY,value TEXT NOT NULL); CREATE TABLE layers(id INTEGER PRIMARY KEY,name TEXT UNIQUE NOT NULL,fields TEXT NOT NULL,count INTEGER NOT NULL); CREATE TABLE features(id INTEGER PRIMARY KEY,layer INTEGER NOT NULL,feature TEXT NOT NULL,ewkb BLOB NOT NULL); CREATE VIRTUAL TABLE spatial USING rtree(id,minx,maxx,miny,maxy,minlayer,maxlayer);")
    data={}
    for i,layer in enumerate(layers,1):
        require(layer["id"] not in data and isinstance(layer["fields"],dict),"invalid layer")
        data[layer["id"]]=(i,layer["fields"],0);db.execute("INSERT INTO layers VALUES(?,?,?,0)",(i,layer["id"],json.dumps(layer["fields"],separators=(",",":"))))
    db.commit(); number=0; raw=0; extent=[math.inf,math.inf,-math.inf,-math.inf]
    def space():
        size=os.path.getsize(path)+sum(os.path.getsize(p) for p in (path+"-journal",path+"-wal") if os.path.exists(p))
        require(size<limit and shutil.disk_usage(Path(path).parent).free>reserve+MAX_ROW*2,"archive disk budget exceeded")
    space()
    while True:
        row=read_line()
        if row.get("complete") is True:break
        i,fields,count=data[row["layer"]];f=row["feature"];g=f["geometry"];props=f["properties"]
        require(f.get("type")=="Feature" and isinstance(props,dict),"invalid feature properties")
        require(set(props)==set(fields),"attribute contract changed")
        render_bbox=bounds_geometry(g);bbox=row["bbox"]
        require(len(bbox)==4 and all(type(x) in (float,int) and math.isfinite(x) for x in bbox) and bbox[0]<=bbox[2] and bbox[1]<=bbox[3],"invalid feature bounds")
        # Conservative union: retain original source bounds even if configured
        # fixed overview simplification changed the rendered path.
        bbox=[min(bbox[0],render_bbox[0])-1e-8,min(bbox[1],render_bbox[1])-1e-8,max(bbox[2],render_bbox[2])+1e-8,max(bbox[3],render_bbox[3])+1e-8]
        wkb=base64.b64decode(row["ewkb"],validate=True); require(len(wkb)>=5,"invalid full EWKB")
        feature=json.dumps(f,separators=(",",":"),ensure_ascii=False,allow_nan=False)
        raw+=len(feature.encode())+len(wkb)+128
        require(raw<limit,"raw archive byte budget exceeded")
        number+=1
        db.execute("INSERT INTO features VALUES(?,?,?,?)",(number,i,feature,wkb))
        db.execute("INSERT INTO spatial VALUES(?,?,?,?,?,?,?)",(number,bbox[0],bbox[2],bbox[1],bbox[3],i,i))
        data[row["layer"]]=(i,fields,count+1)
        extent=[min(extent[0],bbox[0]),min(extent[1],bbox[1]),max(extent[2],bbox[2]),max(extent[3],bbox[3])]
        if number%512==0:db.commit();space()
    require(row["count"]==number,"incomplete source stream")
    for name,(i,fields,count) in data.items():db.execute("UPDATE layers SET count=? WHERE id=?",(count,i))
    db.execute("INSERT INTO metadata VALUES('manifest',?)",(json.dumps({"format":FORMAT,"complete":True,"scope":"all_available_filtered_source_rows","feature_count":number,"bounds":extent if number else None,"revision":head["revision"]},separators=(",",":")),))
    db.commit();space()
    require(db.execute("PRAGMA quick_check").fetchone()==("ok",),"archive integrity failure")
    require(db.execute("SELECT COUNT(*) FROM spatial").fetchone()[0]==number,"incomplete spatial index")
    db.close()
def open_archive(path):
    db=sqlite3.connect(Path(path).resolve().as_uri()+"?mode=ro&immutable=1",uri=True)
    db.execute("PRAGMA query_only=ON")
    m=json.loads(db.execute("SELECT value FROM metadata WHERE key='manifest'").fetchone()[0])
    require(m["format"]==FORMAT and m["complete"] is True and m["scope"]=="all_available_filtered_source_rows","unsealed archive")
    return db,m
def selected(props,zoom):
    if zoom is None:return True
    field=zoom["field"];value=props.get(field)
    if field not in props:
        keys=field.split(".")
        value=props
        if len(keys)>4 or any(not k for k in keys):value=None
        else:
            for k in keys:value=value.get(k) if isinstance(value,dict) else None
    return (type(value)==str and value in zoom["exceptions"])!=zoom["default"]
def reader(mode,path,layer,fields,bbox=None,zoom=None):
    db,m=open_archive(path)
    row=db.execute("SELECT id,fields,count FROM layers WHERE name=?",(layer,)).fetchone()
    require(row is not None,"unknown sealed layer")
    ident,contract,count=row;contract=json.loads(contract);require(set(fields)==set(contract),"immutable attribute contract")
    if mode=="inspect":
        print(json.dumps({"min_zoom":0,"max_zoom":22,"fields":contract,"full_features":True,"feature_count":count,"bounds":m["bounds"]},separators=(",",":")));return
    require(bbox is not None and len(bbox)==4 and all(math.isfinite(v) for v in bbox),"invalid tile bounds")
    west,south,east,north=bbox;require(west<=east and south<=north,"invalid tile bbox")
    # R-tree uses outward-rounded coordinates. Never return an incomplete
    # collection: count/size/deadline overflow fails the entire request.
    end=time.monotonic()+12
    db.set_progress_handler(lambda: int(time.monotonic()>end),10000)
    rows=db.execute("SELECT f.feature FROM spatial AS s CROSS JOIN features AS f ON f.id=s.id WHERE s.minlayer<=? AND s.maxlayer>=? AND s.minx<=? AND s.maxx>=? AND s.miny<=? AND s.maxy>=? AND f.layer=? ORDER BY f.id",(ident,ident,east,west,north,south,ident))
    payload=[];size=64
    for (feature,) in rows:
        require(time.monotonic()<=end,"archive query timeout")
        if not selected(json.loads(feature)["properties"],zoom):continue
        size+=len(feature.encode())+1
        require(len(payload)<MAX_FEATURES and size<=MAX_REPLY,"archive render feature/byte budget")
        payload.append(feature)
    print('{"type":"FeatureCollection","features":['+','.join(payload)+']}')
if __name__=="__main__":
    mode=sys.argv[1]
    if mode=="write":write(sys.argv[2])
    elif mode=="free":print(shutil.disk_usage(sys.argv[2]).free)
    else:reader(mode,sys.argv[2],sys.argv[3],json.loads(sys.argv[4]),json.loads(sys.argv[5]) if len(sys.argv)>5 else None,json.loads(sys.argv[6]) if len(sys.argv)>6 else None)
