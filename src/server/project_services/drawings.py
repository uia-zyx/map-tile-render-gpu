"""Private project GeoPackage, append-only initial editable layer stage.
No external datasource, arbitrary identifiers or user SQL. Revisions are
immutable; a retry of the same prepared append is idempotent.
"""
import json
import math
import os
from pathlib import Path
import re
import sqlite3
import struct
import sys
from osgeo import ogr, osr, gdal

gdal.UseExceptions()
ogr.UseExceptions()
GPKG = 0x47504B47
MAX_FEATURES = 500
MAX_BYTES = 64 * 1024 * 1024
MAX_OUTPUT = 2 * 1024 * 1024
TYPES = {"point": "Point", "line": "LineString", "polygon": "Polygon"}
class Invalid(Exception): pass
class Conflict(Exception): pass
class Missing(Exception): pass

def require(condition):
    if not condition: raise Invalid()

def text(value, limit):
    require(isinstance(value, str) and len(value.encode("utf-8")) <= limit)
    require(not any(ord(c) < 32 for c in value))
    return value

def geometry(value, kind):
    require(isinstance(value, dict) and set(value) == {"type", "coordinates"} and value["type"] == TYPES[kind])
    coords = value["coordinates"]
    positions = 0
    def point(p):
        nonlocal positions
        require(isinstance(p, list) and len(p) == 2 and all(type(v) in (int,float) and math.isfinite(v) for v in p))
        require(-180 <= p[0] <= 180 and -85.05112878 <= p[1] <= 85.05112878)
        positions += 1
        require(positions <= 5000)
    def line(points, ring=False):
        require(isinstance(points, list) and len(points) >= (4 if ring else 2))
        for p in points: point(p)
        require(len(set(tuple(p) for p in points)) >= (3 if ring else 2))
        if ring: require(points[0] == points[-1])
    if kind == "point": point(coords)
    elif kind == "line": line(coords)
    else:
        require(isinstance(coords,list) and 1 <= len(coords) <= 64)
        for ring in coords: line(ring,True)
    geom = ogr.CreateGeometryFromJson(json.dumps(value, separators=(",",":")))
    require(geom is not None and not geom.IsEmpty() and geom.IsValid() and geom.GetCoordinateDimension() == 2)
    return b"GP\x00\x01" + struct.pack("<i",4326) + bytes(geom.ExportToWkb(ogr.wkbNDR))

def init(conn):
    # Core GeoPackage metadata and WGS84 spatial reference. Do not initialize
    # a nonempty external SQLite database or overwrite an existing package.
    app = conn.execute("PRAGMA application_id").fetchone()[0]
    tables = conn.execute("SELECT name FROM sqlite_master WHERE type='table'").fetchall()
    if tables:
        require(app == GPKG and ("rustmap_drawings",) in tables)
        return
    require(app == 0)
    conn.executescript("""
    BEGIN IMMEDIATE;
    PRAGMA application_id=1196444487;
    PRAGMA user_version=10300;
    CREATE TABLE gpkg_spatial_ref_sys (srs_name TEXT NOT NULL,srs_id INTEGER NOT NULL PRIMARY KEY,organization TEXT NOT NULL,organization_coordsys_id INTEGER NOT NULL,definition TEXT NOT NULL,description TEXT);
    CREATE TABLE gpkg_contents (table_name TEXT NOT NULL PRIMARY KEY,data_type TEXT NOT NULL,identifier TEXT UNIQUE,description TEXT DEFAULT '',last_change DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),min_x DOUBLE,min_y DOUBLE,max_x DOUBLE,max_y DOUBLE,srs_id INTEGER,FOREIGN KEY(srs_id) REFERENCES gpkg_spatial_ref_sys(srs_id));
    CREATE TABLE gpkg_geometry_columns (table_name TEXT NOT NULL,column_name TEXT NOT NULL,geometry_type_name TEXT NOT NULL,srs_id INTEGER NOT NULL,z TINYINT NOT NULL,m TINYINT NOT NULL,PRIMARY KEY(table_name,column_name),UNIQUE(table_name),FOREIGN KEY(table_name) REFERENCES gpkg_contents(table_name),FOREIGN KEY(srs_id) REFERENCES gpkg_spatial_ref_sys(srs_id));
    CREATE TABLE rustmap_drawings (id TEXT PRIMARY KEY,geometry TEXT NOT NULL,title TEXT NOT NULL,revision INTEGER NOT NULL);
    """)
    srs = osr.SpatialReference()
    srs.ImportFromEPSG(4326)
    conn.executemany("INSERT INTO gpkg_spatial_ref_sys VALUES (?,?,?,?,?,?)", [
       ("Undefined Cartesian",-1,"NONE",-1,"undefined","undefined Cartesian"),
       ("Undefined Geographic",0,"NONE",0,"undefined","undefined geographic"),
       ("WGS 84",4326,"EPSG",4326,srs.ExportToWkt(),"WGS 84")])
    conn.commit()

def snapshot(conn, quoted, revision):
    features=[]
    for fid,blob,name,note in conn.execute("SELECT fid,geom,name,note FROM "+quoted+" WHERE revision<=? ORDER BY revision",(revision,)):
        require(len(features)<MAX_FEATURES and blob[:8]==b"GP\x00\x01"+struct.pack("<i",4326))
        geom=ogr.CreateGeometryFromWkb(blob[8:])
        require(geom is not None and not geom.IsEmpty())
        features.append({"type":"Feature","id":fid,"geometry":json.loads(geom.ExportToJson()),"properties":{"id":fid,"name":name,"note":note}})
    require(len(features)==revision)
    result={"type":"FeatureCollection","features":features}
    require(len(json.dumps(result,separators=(",",":"),ensure_ascii=False).encode())<=MAX_OUTPUT)
    return result

def run(path, req):
    require(os.path.isfile(path) and not os.path.islink(path) and os.path.getsize(path) <= MAX_BYTES)
    key = req["id"]
    require(isinstance(key,str) and re.fullmatch(r"draw-[a-f0-9]{16}",key))
    table = key.replace("-","_")
    kind = req["geometry"]
    require(kind in TYPES)
    op = req["op"]
    # Fixed SQL identifiers only, all values via parameters.
    quoted = '"' + table + '"'
    readonly = op == "read"
    if readonly:
        require(os.path.getsize(path)>0)
        conn = sqlite3.connect(Path(path).resolve().as_uri() + "?mode=ro", uri=True, timeout=2)
    else:
        conn = sqlite3.connect(path,timeout=2)
        conn.execute("PRAGMA foreign_keys=ON")
        conn.execute("PRAGMA max_page_count=16384")
        init(conn)
    try:
        require(conn.execute("PRAGMA application_id").fetchone()[0] == GPKG)
        if not readonly: conn.execute("BEGIN IMMEDIATE")
        row = conn.execute("SELECT geometry,title,revision FROM rustmap_drawings WHERE id=?",(key,)).fetchone()
        if op == "create":
            title = text(req["title"],256)
            require(bool(title.strip()))
            if row:
                if row != (kind,title,0): raise Conflict()
            else:
                require(conn.execute("SELECT count(*) FROM rustmap_drawings").fetchone()[0] < 32)
                conn.execute("CREATE TABLE "+quoted+" (fid INTEGER PRIMARY KEY AUTOINCREMENT,geom BLOB NOT NULL,name TEXT NOT NULL,note TEXT NOT NULL,revision INTEGER NOT NULL UNIQUE)")
                conn.execute("INSERT INTO gpkg_contents(table_name,data_type,identifier,description,srs_id) VALUES (?,'features',?,?,4326)",(table,table,title))
                conn.execute("INSERT INTO gpkg_geometry_columns VALUES (?,'geom',?,4326,0,0)",(table,TYPES[kind].upper()))
                conn.execute("INSERT INTO rustmap_drawings VALUES (?,?,?,0)",(key,kind,title))
            conn.commit()
            return {"revision":0}
        if not row or row[0] != kind: raise Missing()
        revision = req["revision"]
        require(type(revision) is int and 0 <= revision <= MAX_FEATURES)
        if op == "append":
            require(revision < MAX_FEATURES)
            name = text(req.get("name",""),256)
            note = text(req.get("note",""),1024)
            blob = geometry(req["feature"],kind)
            if row[2] == revision+1:
                previous = conn.execute("SELECT geom,name,note FROM "+quoted+" WHERE revision=?",(revision+1,)).fetchone()
                if previous != (blob,name,note): raise Conflict()
            elif row[2] != revision: raise Conflict()
            else:
                current_bytes = conn.execute("SELECT coalesce(sum(length(geom)+length(name)+length(note)),0) FROM "+quoted).fetchone()[0]
                require(current_bytes+len(blob)+len(name.encode())+len(note.encode()) <= 350000)
                conn.execute("INSERT INTO "+quoted+"(geom,name,note,revision) VALUES (?,?,?,?)",(blob,name,note,revision+1))
                conn.execute("UPDATE rustmap_drawings SET revision=? WHERE id=?",(revision+1,key))
                conn.execute("UPDATE gpkg_contents SET last_change=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE table_name=?",(table,))
            snapshot(conn,quoted,revision+1)
            conn.commit()
            return {"revision":revision+1}
        require(op=="read" and revision<=row[2])
        return snapshot(conn,quoted,revision)
    finally:
        conn.close()

try:
    raw=sys.stdin.buffer.read(131073)
    require(len(raw)<=131072)
    result=run(sys.argv[1],json.loads(raw))
    out=json.dumps(result,separators=(",",":"),ensure_ascii=False).encode()
    require(len(out)<=MAX_OUTPUT)
    sys.stdout.buffer.write(out)
except Invalid: sys.exit(2)
except Conflict: sys.exit(3)
except Missing: sys.exit(4)
except Exception: sys.exit(5)
