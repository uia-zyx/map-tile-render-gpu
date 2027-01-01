"""Lossless bounded-stream import of generated contour lines into PostGIS.
Only generation-owned tables and fixed managed contour files are accepted.
"""
import math
import struct
from psycopg2 import sql
from regional_data import CONTOUR_STORAGE,CONTOUR_FILE_MAX_BYTES,regular,remaining,contour_file_suffix,LEGACY_CONTOUR_STORAGE

TABLES={"contours":"contours","index-contours":"index_contours"}
# A single contour may cross an entire region. Subdivide only by existing
# vertices, not simplification; adjacent parts share the exact endpoint.
# This keeps bbox index hits local, without inventing or removing a vertex.
CHUNK_POINTS=512

def names(terrain):
    storage=terrain.get("contour_storage",LEGACY_CONTOUR_STORAGE)
    contour_file_suffix(storage)
    if storage!=CONTOUR_STORAGE:return {}
    counts=terrain["contour_counts"]
    if any(n not in TABLES or type(c) is not int or c<=0 for n,c in counts.items()):
        raise RuntimeError("Invalid managed contour inventory")
    return {n:TABLES[n] for n in TABLES if n in counts}

def expected_relations(schema,terrain):
    return {(schema,t,k) for name in names(terrain).values()
            for t,k in ((name,"r"),(name+"_pkey","i"),(name+"_way_gix","i"))}

def contour_source_rows(path,deadline):
    """Yield every source line as consecutive EWKB parts, one bounded row
    at a time. Both ELEV and source feature number are preserved."""
    from osgeo import ogr,osr
    ogr.UseExceptions()
    regular(path,CONTOUR_FILE_MAX_BYTES)
    ds=ogr.Open(str(path),0)
    if ds is None or ds.GetLayerCount()!=1:raise RuntimeError("Invalid generated contour dataset")
    layer=ds.GetLayer()
    source=layer.GetSpatialRef()
    if source is None or not source.IsProjected():raise RuntimeError("Generated contours require projected DEM CRS")
    source.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    dst=osr.SpatialReference();dst.ImportFromEPSG(3857);dst.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    transform=osr.CoordinateTransformation(source,dst)
    for feature in layer:
        remaining(deadline)
        geom=feature.GetGeometryRef()
        if geom is None or ogr.GT_Flatten(geom.GetGeometryType())!=ogr.wkbLineString or geom.GetPointCount()<2:
            raise RuntimeError("Invalid generated contour line; no geometry skipped")
        elevation=feature.GetField("ELEV");identifier=feature.GetField("ID")
        if elevation is None or not math.isfinite(elevation) or type(identifier) is not int or identifier<0:
            raise RuntimeError("Invalid generated contour ID or elevation")
        n=geom.GetPointCount()
        for part,start in enumerate(range(0,n-1,CHUNK_POINTS-1)):
            remaining(deadline)
            points=transform.TransformPoints([geom.GetPoint(i)[:2] for i in range(start,min(n,start+CHUNK_POINTS))])
            if any(not math.isfinite(x) or not math.isfinite(y) for x,y,*_ in points):
                raise RuntimeError("Contour coordinate reprojection failed")
            # Standard little-endian EWKB LINESTRING with explicit SRID 3857.
            wkb=bytearray(struct.pack("<BIII",1,0x20000002,3857,len(points)))
            for x,y,*_ in points:wkb.extend(struct.pack("<dd",x,y))
            yield identifier,part,elevation,bytes(wkb)
    layer=ds=None

class CopyStream:
    def __init__(self,path,deadline):
        self.rows=iter(contour_source_rows(path,deadline))
        self.buffer=b""
        self.features=0
        self.parts=0
    def read(self,size=65536):
        if size<=0:raise ValueError("COPY requires a bounded read")
        data=bytearray(self.buffer)
        while len(data)<size:
            try:identifier,part,height,wkb=next(self.rows)
            except StopIteration:break
            self.parts+=1
            if part==0:self.features+=1
            data.extend(f"{identifier}\t{part}\t{height}\t{wkb.hex()}\n".encode("ascii"))
        self.buffer=bytes(data[size:])
        return bytes(data[:size])

def install(cur,schema,folder,terrain,deadline):
    records={}
    for name,table in names(terrain).items():
        target=sql.SQL("{}.{}").format(sql.Identifier(schema),sql.Identifier(table))
        def budget():
            seconds=remaining(deadline)
            if seconds is not None:cur.execute("SELECT set_config('statement_timeout',%s,true)",(str(max(1,int(seconds*1000))),))
        budget()
        cur.execute(sql.SQL('''CREATE TABLE {} (
            source_id bigint NOT NULL, part integer NOT NULL,
            "ELEV" double precision NOT NULL, way geometry(LineString,3857) NOT NULL,
            PRIMARY KEY(source_id,part))''').format(target))
        stream=CopyStream(folder/(name+".fgb"),deadline)
        cur.copy_expert(sql.SQL('COPY {} (source_id,part,"ELEV",way) FROM STDIN').format(target),stream)
        if stream.features!=terrain["contour_counts"][name] or stream.parts<stream.features:
            raise RuntimeError("Complete contour COPY feature accounting mismatch")
        if cur.rowcount!=stream.parts:raise RuntimeError("Complete contour COPY row accounting mismatch")
        budget()
        cur.execute(sql.SQL("CREATE INDEX {} ON {} USING GIST(way)").format(sql.Identifier(table+"_way_gix"),target))
        budget();cur.execute(sql.SQL("ANALYZE {}").format(target))
        records[name]={"source_features":stream.features,"indexed_parts":stream.parts}
        print(f"Contour source {name}: {stream.features} original lines, {stream.parts} indexed parts",flush=True)
    return records

def grant_reader(cur,schema,terrain):
    tables=names(terrain)
    if not tables:return
    cur.execute("SELECT has_schema_privilege('region_reader',%s,'USAGE')",(schema,))
    if not cur.fetchone()[0]:
        cur.execute(sql.SQL("GRANT USAGE ON SCHEMA {} TO region_reader").format(sql.Identifier(schema)))
    for table in tables.values():
        cur.execute("SELECT has_table_privilege('region_reader',%s,'SELECT')",(schema+"."+table,))
        if not cur.fetchone()[0]:
            cur.execute(sql.SQL("GRANT SELECT ON {}.{} TO region_reader").format(sql.Identifier(schema),sql.Identifier(table)))
            print("Restored managed contour reader access",table,flush=True)
