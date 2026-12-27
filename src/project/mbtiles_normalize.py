"""Rebuild an untrusted, flat raster MBTiles into a private canonical SQLite DB."""
import io
import json
import math
import os
import pathlib
import sqlite3
import sys
import warnings
from PIL import Image

MAX_FILE = 32 * 1024 * 1024
MAX_BLOB = 1024 * 1024
MAX_TILES = 4096
MAX_ZOOM = 22

def check(condition):
    if not condition:
        raise ValueError("invalid or unsupported flat raster MBTiles")

def main(source, target):
    path = pathlib.Path(source).resolve()
    check(100 <= path.stat().st_size <= MAX_FILE)
    with path.open('rb') as f:
        check(f.read(16) == b'SQLite format 3\0')
    conn = sqlite3.connect(path.as_uri() + '?mode=ro&immutable=1', uri=True)
    conn.enable_load_extension(False)
    conn.execute('PRAGMA trusted_schema=OFF')
    conn.execute('PRAGMA query_only=ON')
    conn.execute('PRAGMA cache_size=-4096')
    if hasattr(conn, 'setlimit'):
        conn.setlimit(sqlite3.SQLITE_LIMIT_LENGTH, MAX_BLOB + 4096)
        conn.setlimit(sqlite3.SQLITE_LIMIT_SQL_LENGTH, 16384)
    # Read only normal physical tables; reject views/virtual tables/generated
    # columns. The original never reaches GDAL and never gets persisted.
    schema = conn.execute("SELECT type,name,sql FROM sqlite_master LIMIT 65").fetchall()
    check(len(schema) <= 64)
    tables = {name: sql for typ, name, sql in schema if typ == 'table' and not name.startswith('sqlite_')}
    check(set(tables) == {'metadata', 'tiles'})
    check(all(sql and sql.upper().lstrip().startswith('CREATE TABLE') for sql in tables.values()))
    check(all(typ in ('table', 'index') for typ, _, _ in schema))
    for table, names in [('metadata', {'name','value'}),('tiles', {'zoom_level','tile_column','tile_row','tile_data'})]:
        fields = conn.execute(f'PRAGMA table_xinfo({table})').fetchall()
        check({field[1] for field in fields} == names and all(field[6] == 0 for field in fields))
    meta = {}
    for key, value in conn.execute('SELECT name,value FROM metadata LIMIT 65'):
        check(type(key) is str and type(value) is str and len(key) <= 128 and len(value) <= 8192 and key not in meta)
        meta[key] = value
        check(len(meta) <= 64)
    fmt = meta.get('format', '').lower()
    check(fmt in ('png','jpg','jpeg') and meta.get('scheme','tms').lower() == 'tms')
    if fmt == 'jpeg':
        fmt = 'jpg'

    out = sqlite3.connect(target)
    out.execute('PRAGMA page_size=4096')
    out.execute('PRAGMA journal_mode=DELETE')
    out.execute('PRAGMA max_page_count=8192')
    out.executescript('CREATE TABLE metadata(name TEXT PRIMARY KEY,value TEXT NOT NULL);'
                      'CREATE TABLE tiles(zoom_level INTEGER NOT NULL,tile_column INTEGER NOT NULL,tile_row INTEGER NOT NULL,tile_data BLOB NOT NULL,PRIMARY KEY(zoom_level,tile_column,tile_row));')
    count, minzoom, maxzoom = 0, MAX_ZOOM, 0
    sample = None
    west, south, east, north = 180., 90., -180., -90.
    Image.MAX_IMAGE_PIXELS = 256 * 256
    warnings.simplefilter('error', Image.DecompressionBombWarning)
    for z, x, row, blob in conn.execute('SELECT zoom_level,tile_column,tile_row,tile_data FROM tiles LIMIT 4097'):
        count += 1
        check(count <= MAX_TILES and type(z) is int and 0 <= z <= MAX_ZOOM)
        n = 1 << z
        check(type(x) is int and type(row) is int and 0 <= x < n and 0 <= row < n)
        check(type(blob) is bytes and 0 < len(blob) <= MAX_BLOB)
        # Decode and re-encode every tile, eliminating embedded text, profiles,
        # exotic auxiliary chunks and any discrepancy between metadata/bytes.
        # JPEG tiles stay JPEG-compatible in input, become lossless RGBA PNG in
        # the sanitized archive so no second lossy compression is introduced.
        with Image.open(io.BytesIO(blob), formats=['PNG' if fmt == 'png' else 'JPEG']) as im:
            check(im.size == (256,256) and getattr(im,'n_frames',1) == 1)
            im.load()
            rgba = im.convert('RGBA')
        clean = io.BytesIO()
        rgba.save(clean, format='PNG', compress_level=1)
        data = clean.getvalue()
        check(len(data) <= MAX_BLOB)
        out.execute('INSERT INTO tiles VALUES(?,?,?,?)', (z,x,row,data))
        y = n - 1 - row
        if sample is None or z > sample[0]:
            sample = [z,x,y]
        west, east = min(west, x/n*360-180), max(east,(x+1)/n*360-180)
        def lat(q): return math.degrees(math.atan(math.sinh(math.pi*(1-2*q/n))))
        south,north = min(south,lat(y+1)),max(north,lat(y))
        minzoom,maxzoom = min(minzoom,z),max(maxzoom,z)
    check(count > 0)
    # Optional standard geographic bounds may restrict edge tiles. Require
    # finite valid coordinates within the actual tiles' envelope, no wrap.
    if 'bounds' in meta:
        b = [float(v) for v in meta['bounds'].split(',')]
        check(len(b)==4 and all(math.isfinite(v) for v in b))
        check(west-1e-5 <= b[0] < b[2] <= east+1e-5 and south-1e-5 <= b[1] < b[3] <= north+1e-5)
        west,south,east,north = max(west,b[0]),max(south,b[1]),min(east,b[2]),min(north,b[3])
    bounds = [west,south,east,north]
    check(west < east and south < north)
    out.executemany('INSERT INTO metadata VALUES(?,?)',[
        ('name','Imported raster tiles'),('format','png'),('type','overlay'),('version','1.3'),
        ('minzoom',str(minzoom)),('maxzoom',str(maxzoom)),('bounds',','.join(str(v) for v in bounds))
    ])
    out.commit()
    out.close()
    conn.close()
    check(0 < os.path.getsize(target) <= MAX_FILE)
    print(json.dumps({'kind':'raster_tiles','tile_count':count,'min_zoom':minzoom,'max_zoom':maxzoom,'format':fmt,'bounds_wgs84':bounds,'sample_xyz':sample},allow_nan=False))

if __name__ == '__main__':
    main(*sys.argv[1:])
