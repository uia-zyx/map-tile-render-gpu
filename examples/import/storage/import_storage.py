"""Immutable, streaming regional PBF importer for optional alternative stores.
Spatial home-cell partitions retain complete original WKB; no cell clipping or duplication.
"""
from __future__ import annotations
import argparse, collections, hashlib, json, math, os, re, secrets, shutil, struct, subprocess, sys
from pathlib import Path
import urllib.parse, urllib.request, zlib
import pyarrow as pa
import pyarrow.parquet as pq

HERE=Path(__file__).resolve().parent
VERSION="osm-storage-v1"
FAMILY=("point","line","polygon","relation")
PARQUET_TYPES={"point":["Point","MultiPoint"],"line":["LineString","MultiLineString"],"polygon":["Polygon","MultiPolygon"],"relation":[]}
def canonical(x):return json.dumps(x,ensure_ascii=False,sort_keys=True,separators=(",",":"),allow_nan=False)
def digest(path):
    h=hashlib.sha256()
    with Path(path).open("rb") as f:
        for b in iter(lambda:f.read(8*1024*1024),b""):h.update(b)
    return h.hexdigest()
def write_json(path,x):
    with path.open("x",encoding="utf-8") as f:f.write(canonical(x)+"\n");f.flush();os.fsync(f.fileno())
def sync_dir(path):
    if os.name!="nt":
        fd=os.open(path,os.O_RDONLY)
        try:os.fsync(fd)
        finally:os.close(fd)
def home_cell(b,zmax):
    """Equirectangular cell; choose deepest fully containing bbox. Closed boundaries.
    For a feature crossing any split, its complete geometry lives at an ancestor.
    A query intersects cells at every ancestor depth and then filters row bbox/exact geometry.
    """
    if len(b)!=4 or not all(math.isfinite(v) for v in b) or not (-180<=b[0]<=b[2]<=180 and -90<=b[1]<=b[3]<=90):raise ValueError("invalid bbox")
    for z in range(zmax,-1,-1):
        n=1<<z
        def x(v):return min(n-1,max(0,int((v+180)*n/360)))
        def y(v):return min(n-1,max(0,int((v+90)*n/180)))
        if x(b[0])==x(b[2]) and y(b[1])==y(b[3]):return z,x(b[0]),y(b[1])
    raise AssertionError("world cell missing")
def cell_bounds(cell):
    z,x,y=cell;n=1<<z
    return [-180+x*360/n,-90+y*180/n,-180+(x+1)*360/n,-90+(y+1)*180/n]
def intersects(a,b):return a[0]<=b[2] and b[0]<=a[2] and a[1]<=b[3] and b[1]<=a[3]
def schema(family):
    # GeoParquet 1.1 uses WKB with OGC:CRS84 (default if crs omitted), lon/lat axes.
    geo={"version":"1.1.0","primary_column":"geometry_wkb","columns":{"geometry_wkb":{"encoding":"WKB","geometry_types":[],"covering":{"bbox":{k:[k] for k in ("xmin","ymin","xmax","ymax")}}}}}
    # Covering paths must identify leaf columns; each direct bbox column is valid.
    return pa.schema([pa.field("feature_id",pa.string(),False),pa.field("geometry_wkb",pa.binary(),False),*(pa.field(k,pa.float64(),False) for k in ("xmin","ymin","xmax","ymax")),pa.field("properties_json",pa.string(),False)],metadata={b"geo":canonical(geo).encode()})
def row_of(record):
    b=record["bbox"];f=record["family"]
    if f not in FAMILY:raise ValueError("invalid family")
    return f,b,{"feature_id":record["feature_id"],"geometry_wkb":bytes.fromhex(record["geometry_wkb"]),"xmin":b[0],"ymin":b[1],"xmax":b[2],"ymax":b[3],"properties_json":canonical(record["properties"])}
class PartWriter:
    """Bounded rows plus bounded open writers; deterministic part names. No DB needed."""
    def __init__(self,root,zmax,max_open=32,batch=8192):
        self.root=root;self.zmax=zmax;self.max_open=max_open;self.batch=batch
        self.open=collections.OrderedDict();self.seq=collections.defaultdict(int);self.count=collections.Counter()
        self.pending=collections.defaultdict(list);self.n=0;self.pending_bytes=0;self.files=[]
        for f in FAMILY:(root/f).mkdir(parents=True)
    def feed(self,f,b,row):
        key=(f,*home_cell(b,self.zmax));self.pending[key].append(row);self.n+=1;self.pending_bytes+=len(row["geometry_wkb"])+len(row["properties_json"].encode())+128;self.count[f]+=1
        if self.n>=self.batch or self.pending_bytes>=64*1024*1024:self.flush()
    def flush(self):
        for key,rows in sorted(self.pending.items()):
            if not rows:continue
            if key not in self.open:
                if len(self.open)>=self.max_open:self.close_one(next(iter(self.open)))
                f,z,x,y=key;seq=self.seq[key];self.seq[key]+=1
                path=self.root/f/f"part-z{z:02d}-x{x:05d}-y{y:05d}-{seq:06d}.parquet"
                self.open[key]=(path,pq.ParquetWriter(path,schema(f),compression="zstd",use_dictionary=["feature_id"],write_statistics=True))
            self.open.move_to_end(key);self.open[key][1].write_table(pa.Table.from_pylist(rows,schema=schema(key[0])),row_group_size=self.batch)
        self.pending.clear();self.n=0;self.pending_bytes=0
    def close_one(self,key):
        path,w=self.open.pop(key);w.close()
        with path.open("rb") as f:os.fsync(f.fileno())
        self.files.append({"path":str(path.relative_to(self.root)),"cell":list(key[1:]),"rows":pq.ParquetFile(path).metadata.num_rows,"bytes":path.stat().st_size,"sha256":digest(path)})
    def finish(self):
        self.flush()
        for key in list(self.open):self.close_one(key)
        # Empty family directories get a valid empty parquet schema for readers.
        for f in FAMILY:
            if self.count[f]==0:
                path=self.root/f/"part-z00-x00000-y00000-000000.parquet"
                pq.write_table(pa.Table.from_pylist([],schema=schema(f)),path)
                with path.open("rb") as file:os.fsync(file.fileno())
                self.files.append({"path":str(path.relative_to(self.root)),"cell":[0,0,0],"rows":0,"bytes":path.stat().st_size,"sha256":digest(path)})
        return sorted(self.files,key=lambda x:x["path"])
def varint(n):
    b=bytearray()
    while n>=128:b.append((n&127)|128);n>>=7
    b.append(n);return b
def click_payload(rows):
    out=bytearray()
    def string(v):
        if isinstance(v,str):v=v.encode()
        out.extend(varint(len(v)));out.extend(v)
    for r in rows:
        string(r["feature_id"]);string(r["geometry_wkb"]);out.extend(struct.pack("<4d",*(r[k] for k in ("xmin","ymin","xmax","ymax"))));string(r["properties_json"])
    return bytes(out)
class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self,*args,**kwargs):raise ValueError("ClickHouse redirects refused")
class ClickWriter:
    def __init__(self,url,user,password,revision):
        u=urllib.parse.urlsplit(url)
        if u.scheme not in ("http","https") or not u.hostname or u.username or u.password or u.query or u.fragment:raise ValueError("ClickHouse must be a fixed HTTP(S) URL, credentials in env")
        self.url=url;self.user=user;self.password=password;self.db="rms_"+revision
        self.query(f"CREATE DATABASE {self.db}")
        for f in FAMILY:self.query(f"CREATE TABLE {self.db}.{f} (feature_id String, geometry_wkb String, xmin Float64, ymin Float64, xmax Float64, ymax Float64, properties_json String) ENGINE=MergeTree ORDER BY (xmin,ymin,feature_id)")
    def query(self,sql,body=b""):
        req=urllib.request.Request(self.url+"?"+urllib.parse.urlencode({"query":sql}),data=body,headers={"X-ClickHouse-User":self.user,"X-ClickHouse-Key":self.password},method="POST")
        with urllib.request.build_opener(NoRedirect()).open(req,timeout=600) as r:return r.read(65536)
    def load(self,root,files,counts):
        # Keep each INSERT batch bounded and commit generation only after exact counts.
        for p in files:
            path=root/p["path"];family=Path(p["path"]).parts[0]
            for batch in pq.ParquetFile(path).iter_batches(batch_size=8192):
                self.query(f"INSERT INTO {self.db}.{family} FORMAT RowBinary",click_payload(batch.to_pylist()))
        for f in FAMILY:
            if int(self.query(f"SELECT count() FROM {self.db}.{f}"))!=counts.get(f,0):raise RuntimeError("ClickHouse generation count mismatch")
        reader=os.environ.get("MAP_CLICKHOUSE_READ_USER")
        if reader:
            if not re.fullmatch(r"[a-zA-Z_][a-zA-Z0-9_]{0,63}",reader):raise ValueError("invalid ClickHouse reader role")
            self.query(f"GRANT SELECT ON {self.db}.* TO {reader}")
        return {"database":self.db,"tables":list(FAMILY)}
def inherited_filters(nodes,parent=None):
    for n in nodes:
        filters=[x for x in (parent,n.get("filter")) if x]
        f=filters[0] if len(filters)==1 else {"op":"and","children":filters} if filters else None
        if n["kind"]=="layer":yield n["layer_id"],f
        elif n["kind"]=="group":yield from inherited_filters(n.get("children",[]),f)
def create_config(rev,store,stage,bbox,db=None):
    draft=json.loads((HERE.parent/"config.json").read_text())
    lookup={}
    families={"areas":"polygon","lines":"line","points":"point"}
    for tree in draft.pop("catalog")["trees"]:
        for lid,filt in inherited_filters(tree["nodes"]):lookup[lid]=(families[tree["table_id"]],filt)
    layers=[]
    for l in draft["layers"]:
        if l["kind"]=="postgis":
            if l["id"] not in lookup:raise ValueError("unmapped configured layer "+l["id"])
            family,filt=lookup[l["id"]]
            l.pop("postgis_simplify_m",None)
            l["kind"]=store;l["source_store"]={"revision":rev}
            if filt:l["source_store"]["filter"]=filt
            if store=="geoparquet":l["path"]=f"../geoparquet/{family}"
            else:
                l["dsn_env"]="MAP_CLICKHOUSE_URL";l["table"]=f"{db}.{family}"
                l["source_store"].update(user_env="MAP_CLICKHOUSE_READ_USER",password_env="MAP_CLICKHOUSE_READ_PASSWORD")
            layers.append(l)
        elif l.get("path")=="paper-background.geojson":
            l["path"]="../vector/paper-background.geojson";layers.append(l)
        # No DEM or other auxiliary sources invented. Existing PostGIS importer remains for full workflow.
    draft["layers"]=layers
    w,s,e,n=bbox;span=max(e-w,n-s)
    draft["view"]={"lon":(w+e)/2,"lat":max(-85.05112878,min(85.05112878,(s+n)/2)),"zoom":max(0,min(19,int(math.floor(math.log2(360/span)))) ) if span>0 else 14}
    (stage/"style").mkdir();(stage/"vector").mkdir();(stage/"raster").mkdir()
    shutil.copyfile(HERE.parent/"paper-background.geojson",stage/"vector"/"paper-background.geojson")
    write_json(stage/"style"/"config.json",draft);write_json(stage/"dem-registry.json",[])
def protobuf_fields(data):
    """Bounded PBF header reader (protobuf wire types from OSM BlobHeader/Blob/HeaderBlock)."""
    def v(i):
        n=0
        for shift in range(0,70,7):
            if i>=len(data):raise ValueError("truncated protobuf header")
            b=data[i];i+=1;n|=(b&127)<<shift
            if b<128:return n,i
        raise ValueError("overlong protobuf varint")
    i=0
    while i<len(data):
        key,i=v(i);field=key>>3;wire=key&7
        if not field:raise ValueError("invalid protobuf field")
        if wire==0:value,i=v(i)
        elif wire==2:
            n,i=v(i)
            if n>len(data)-i:raise ValueError("truncated protobuf field")
            value=data[i:i+n];i+=n
        elif wire in (1,5):
            n=8 if wire==1 else 4
            if n>len(data)-i:raise ValueError("truncated protobuf field")
            value=data[i:i+n];i+=n
        else:raise ValueError("unsupported PBF header wire type")
        yield field,value
def validate_header(src):
    with src.open("rb") as f:
        n=int.from_bytes(f.read(4),"big")
        if not 0<n<=64*1024:raise ValueError("invalid PBF BlobHeader")
        header=dict(protobuf_fields(f.read(n)))
        if header.get(1)!=b"OSMHeader" or not 0<header.get(3,0)<=32*1024*1024:raise ValueError("invalid OSMHeader")
        blob=dict(protobuf_fields(f.read(header[3])))
        if 1 in blob:
            raw=blob[1]
        elif 3 in blob:
            size=blob.get(2,0)
            if not 0<size<=32*1024*1024:raise ValueError("invalid PBF raw header size")
            decomp=zlib.decompressobj();raw=decomp.decompress(blob[3],size+1)
            if len(raw)!=size or not decomp.eof:raise ValueError("invalid compressed PBF header")
        else:raise ValueError("unsupported OSMHeader compression")
        features={v for k,v in protobuf_fields(raw) if k==4}
        if b"OsmSchema-V0.6" not in features or not features<={b"OsmSchema-V0.6",b"DenseNodes"}:
            raise ValueError("current non-history OSM PBF required")
def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--pbf",type=Path,required=True);p.add_argument("--root",type=Path,required=True)
    p.add_argument("--storage",choices=("geoparquet","clickhouse"),required=True);p.add_argument("--partition-zoom",type=int,default=8,choices=range(13));p.add_argument("--sha256");p.add_argument("--max-gib",type=int,default=1024)
    p.add_argument("--gdal-python",default="/usr/bin/python3");a=p.parse_args()
    src=a.pbf.resolve(strict=True);root=a.root.resolve(strict=True)
    if a.pbf.is_symlink() or not src.is_file() or src.stat().st_size>a.max_gib*1024**3 or a.max_gib<1:raise ValueError("invalid PBF input/size")
    sha=digest(src)
    if a.sha256 and sha.lower()!=a.sha256.lower():raise ValueError("PBF SHA256 mismatch")
    # Full non-history PBF source only; cheap header check before conversion. Exact counts recorded for decoded features.
    validate_header(src)
    rev=hashlib.sha256(canonical([VERSION,sha,a.storage,a.partition_zoom,digest(HERE/"pbf_rows.py"),digest(HERE/"osmconf.ini"),digest(HERE/"import_storage.py"),digest(HERE.parent/"config.json")]).encode()).hexdigest()[:16]
    target=root/rev
    if target.exists() or target.is_symlink():raise FileExistsError(f"Existing immutable generation {rev}; no overwrite")
    stage=root/(".stage-"+rev+"-"+secrets.token_hex(4));stage.mkdir(mode=0o700)
    try:
        # Use a distinct GDAL runtime so Arrow doesn't depend on a matching GDAL wheel.
        rows=PartWriter(stage/"geoparquet",a.partition_zoom)
        bounds=[180,90,-180,-90];proc=subprocess.Popen([a.gdal_python,str(HERE/"pbf_rows.py"),str(src)],stdout=subprocess.PIPE,text=True,encoding="utf-8")
        try:
            while line:=proc.stdout.readline(128*1024*1024+1):
                if len(line)>128*1024*1024:raise ValueError("one PBF feature exceeds 128 MiB transfer limit; no publication")
                f,b,r=row_of(json.loads(line));rows.feed(f,b,r)
                bounds=[min(bounds[0],b[0]),min(bounds[1],b[1]),max(bounds[2],b[2]),max(bounds[3],b[3])]
            if proc.wait()!=0:raise RuntimeError("GDAL PBF feature stream failed")
        finally:
            if proc.poll() is None:proc.kill();proc.wait()
        if sum(rows.count.values())==0:raise ValueError("empty feature stream")
        files=rows.finish()
        if digest(src)!=sha:raise ValueError("PBF changed during conversion; no publication")
        database=None
        if a.storage=="clickhouse":
            ch=ClickWriter(os.environ["MAP_CLICKHOUSE_URL"],os.environ["MAP_CLICKHOUSE_WRITER_USER"],os.environ["MAP_CLICKHOUSE_WRITER_PASSWORD"],rev)
            database=ch.load(stage/"geoparquet",files,rows.count)
            # Retain exact same immutable GeoParquet source as independent backup, explicitly documented.
        create_config(rev,a.storage,stage,bounds,database["database"] if database else None)
        source={"sha256":sha,"pbf_bytes":src.stat().st_size,"bbox":bounds}
        manifest={"format":VERSION,"generation":rev,"storage":a.storage,"partition_zoom":a.partition_zoom,"snapshot":source,"feature_counts":dict(rows.count),"files":files,"clickhouse":database,"geometry":"WKB EPSG:4326; original OGR features, no clipping","antimeridian":"conservative numeric bbox reaches common ancestor; no wrapping/reconstruction","relation_policy":"mixed relations retained separately, not rendered"}
        write_json(stage/"manifest.json",manifest);write_json(stage/"source.json",source)
        with (stage/"source.sha256").open("x") as f:f.write(sha+"\n");f.flush();os.fsync(f.fileno())
        with (stage/"vector"/"paper-background.geojson").open("rb") as f:os.fsync(f.fileno())
        for family in FAMILY:sync_dir(stage/"geoparquet"/family)
        for d in (stage/"style",stage/"geoparquet",stage/"vector",stage/"raster",stage):sync_dir(d)
        # Concurrent same revision publishes only one stage, never overwrites existing dirs.
        stage.rename(target);sync_dir(root)
        pointer=root/(".active-"+secrets.token_hex(8))
        with pointer.open("x") as f:f.write(rev+"\n");f.flush();os.fsync(f.fileno())
        pointer.replace(root/"active");sync_dir(root)
        print(canonical({"generation":rev,"storage":a.storage,"counts":dict(rows.count),"parquet_parts":len(files)}))
    except BaseException:
        # Delete only the fresh directory this importer created; preserve prior generations.
        shutil.rmtree(stage,ignore_errors=True);raise
if __name__=="__main__":main()
