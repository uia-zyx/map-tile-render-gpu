"""Read one physical, indexed MBTiles 1.3 vector tile; no extension or SQL input.
MVT 2.1 decode is bounded, selected layer and selected scalar fields only.
No whole-archive extraction; native tile geometry is returned to Rust's Scene.
"""
import json
import math
import pathlib
import sqlite3
import struct
import sys
import zlib

MAX_FILE = 8 * 1024**3
MAX_BLOB = 2 * 1024**2
MAX_PBF = 8 * 1024**2
MAX_FEATURES = 20_000
MAX_VERTICES = 250_000
MAX_OUTPUT = 8 * 1024**2
MAX_META = 128 * 1024
MAX_FIELDS = 128
MAX_EXTENT = 16_384


def check(ok):
    if not ok:
        raise ValueError("unsupported or invalid vector MBTiles")


def open_archive(raw):
    path = pathlib.Path(raw).resolve(strict=True)
    check(path.is_file() and path.suffix.lower() == '.mbtiles' and 100 <= path.stat().st_size <= MAX_FILE)
    # Immutable snapshots cannot safely include uncheckpointed WAL changes.
    wal = pathlib.Path(str(path) + '-wal')
    check(not wal.exists() or wal.stat().st_size == 0)
    with path.open('rb') as f:
        check(f.read(16) == b'SQLite format 3\0')
    db = sqlite3.connect(path.as_uri() + '?mode=ro&immutable=1', uri=True)
    db.enable_load_extension(False)
    db.execute('PRAGMA trusted_schema=OFF')
    db.execute('PRAGMA query_only=ON')
    db.execute('PRAGMA cache_size=-4096')
    if hasattr(db, 'setlimit'):
        db.setlimit(sqlite3.SQLITE_LIMIT_LENGTH, MAX_BLOB + 4096)
        db.setlimit(sqlite3.SQLITE_LIMIT_SQL_LENGTH, 16384)
    schema = db.execute('SELECT type,name,sql FROM sqlite_master LIMIT 65').fetchall()
    check(len(schema) <= 64 and all(t in ('table', 'index') for t, _, _ in schema))
    tables = {name: sql for typ, name, sql in schema if typ == 'table' and not name.startswith('sqlite_')}
    check(set(tables) == {'metadata', 'tiles'} and all(sql and sql.upper().lstrip().startswith('CREATE TABLE') for sql in tables.values()))
    for table, names in [('metadata', {'name','value'}),('tiles', {'zoom_level','tile_column','tile_row','tile_data'})]:
        rows = db.execute(f'PRAGMA table_xinfo({table})').fetchall()
        check({r[1] for r in rows} == names and all(r[6] == 0 for r in rows))
    # Refuse an unindexed scan over arbitrarily large tile archives. Require
    # an ordinary full unique key whose order matches the fixed query.
    indexed = False
    for row in db.execute('PRAGMA index_list(tiles)').fetchall():
        if row[2] != 1 or row[4] != 0:
            continue
        # Index name is data, parameter-bound via table-valued pragma.
        cols = db.execute('SELECT name,cid,key FROM pragma_index_xinfo(?) ORDER BY seqno', (row[1],)).fetchall()
        if [(name,cid) for name,cid,key in cols if key] and [name for name,cid,key in cols if key] == ['zoom_level','tile_column','tile_row'] and all(cid >= 0 for _,cid,key in cols if key):
            indexed = True
    check(indexed)
    return db


def pairs_no_duplicate(pairs):
    result = {}
    for key,value in pairs:
        check(key not in result)
        result[key] = value
    return result


def metadata(db, requested, fields):
    meta = {}
    for key, value in db.execute('SELECT name,value FROM metadata LIMIT 65'):
        check(type(key) is str and type(value) is str and len(key) <= 128 and len(value.encode()) <= MAX_META and key not in meta and len(meta) < 64)
        meta[key] = value
    check(meta.get('format', '').lower() == 'pbf' and meta.get('scheme','tms').lower() == 'tms')
    def zoom(value):
        if type(value) is str:
            check(len(value) <= 2 and value.isascii() and value.isdecimal())
            value = int(value)
        check(type(value) is int and 0 <= value <= 22)
        return value
    lo, hi = zoom(meta.get('minzoom')), zoom(meta.get('maxzoom'))
    global_lo,global_hi=lo,hi
    check(lo <= hi)
    if 'bounds' in meta:
        b = [float(v) for v in meta['bounds'].split(',')]
        check(len(b) == 4 and all(math.isfinite(v) for v in b) and -180 <= b[0] < b[2] <= 180 and -85.051129 <= b[1] < b[3] <= 85.051129)
    layers = json.loads(meta['json'],object_pairs_hook=pairs_no_duplicate)['vector_layers']
    check(type(layers) is list and 1 <= len(layers) <= 64)
    ids = set(); selected = None
    for layer in layers:
        check(type(layer) is dict and type(layer.get('id')) is str and 0 < len(layer['id'].encode()) <= 128 and layer['id'] not in ids)
        ids.add(layer['id'])
        if layer['id'] == requested:
            selected = layer
    check(selected is not None)
    typ = selected.get('fields')
    check(type(typ) is dict and len(typ) <= 512)
    check(type(fields) is list and len(fields) <= MAX_FIELDS and len(set(fields)) == len(fields))
    chosen = {}
    for name in fields:
        check(type(name) is str and 0 < len(name.encode()) <= 128 and name in typ and typ[name] in ('String','Number','Boolean'))
        chosen[name] = typ[name]
    lo = max(lo, zoom(selected.get('minzoom',lo)))
    hi = min(hi, zoom(selected.get('maxzoom',hi)))
    check(lo <= hi)
    snapshot=None
    if 'rustmap_snapshot' in meta:
        snapshot=json.loads(meta['rustmap_snapshot'],object_pairs_hook=pairs_no_duplicate)
        check(type(snapshot) is dict and snapshot.get('complete') is True and type(snapshot.get('ranges')) is list and type(snapshot.get('tile_count')) is int)
        ranges=snapshot['ranges'];check(0<len(ranges)==global_hi-global_lo+1<=23)
        total=0;seen=set()
        for row in ranges:
            check(type(row) is list and len(row)==5 and all(type(v) is int for v in row));z,x0,x1,y0,y1=row
            check(0<=z<=22 and z not in seen and 0<=x0<=x1<1<<z and 0<=y0<=y1<1<<z);seen.add(z);total+=(x1-x0+1)*(y1-y0+1)
        check(0<total<=100000 and total==snapshot['tile_count'] and seen==set(range(global_lo,global_hi+1)))
    result={'min_zoom':lo,'max_zoom':hi,'fields':chosen}
    if snapshot:result.update(sealed=True,ranges=snapshot['ranges'])
    return result


def varint(data, pos):
    value = 0
    for index in range(10):
        check(pos < len(data))
        byte = data[pos];pos += 1
        check(index != 9 or byte <= 1)
        value |= (byte & 127) << (index * 7)
        if byte < 128:
            return value,pos
    raise ValueError('invalid protobuf varint')


def proto(data, limit=500_000):
    pos = count = 0
    while pos < len(data):
        count += 1;check(count <= limit)
        tag,pos = varint(data,pos);number,wire = tag >> 3, tag & 7
        check(0 < number < 1<<29)
        if wire == 0:
            value,pos = varint(data,pos)
        elif wire in (1,5):
            n = 8 if wire == 1 else 4
            check(pos+n <= len(data));value = data[pos:pos+n];pos += n
        elif wire == 2:
            n,pos = varint(data,pos);check(n <= len(data)-pos)
            value=data[pos:pos+n];pos += n
        else:
            raise ValueError('unsupported protobuf wire type')
        yield number,wire,value


def text(data, limit):
    check(type(data) is bytes and 0 < len(data) <= limit)
    result=data.decode('utf-8');check(not any(ord(c)<32 for c in result))
    return result


def scalar(data):
    items = list(proto(data,8));check(len(items)==1)
    field,wire,value=items[0]
    if field == 1 and wire == 2:
        # Empty string is a valid MVT scalar.
        check(len(value)<=2048);value=value.decode('utf-8');check(not any(ord(c)<32 for c in value));return value
    if field == 2 and wire == 5:
        value=struct.unpack('<f',value)[0]
    elif field == 3 and wire == 1:
        value=struct.unpack('<d',value)[0]
    elif field in (4,5,6) and wire == 0:
        if field == 4 and value >= 1<<63:value-=1<<64
        if field == 6:value=(value>>1)^-(value&1)
    elif field == 7 and wire == 0:
        check(value in (0,1));return bool(value)
    else:
        raise ValueError('invalid MVT value')
    # Exact interoperable scalar range; avoid imprecise expression comparisons.
    check(math.isfinite(value) and abs(value)<=2**53)
    return value


def packed(data, limit):
    pos = 0;out=[]
    while pos < len(data):
        value,pos=varint(data,pos);check(value <= 0xffffffff and len(out)<limit);out.append(value)
    return out


def uncompressed(blob):
    check(type(blob) is bytes and 0 < len(blob) <= MAX_BLOB)
    if blob.startswith(b'\x1f\x8b'):
        obj=zlib.decompressobj(31);data=obj.decompress(blob,MAX_PBF+1)
        check(obj.eof and not obj.unused_data and not obj.unconsumed_tail and len(data)<=MAX_PBF)
        return data
    return blob


def geometry(typ, cmds, extent, z, tx, ty, budget):
    pos = 0;x = y = 0;n=1<<z
    def take(command,count_exact=None):
        nonlocal pos
        check(pos<len(cmds));raw=cmds[pos];pos+=1
        count=raw>>3;check(raw&7==command and count>0 and (count_exact is None or count==count_exact))
        return count
    def read_points(count):
        nonlocal pos,x,y
        check(count <= (len(cmds)-pos)//2 and count <= budget[0]);budget[0]-=count
        result=[]
        for _ in range(count):
            a,b=cmds[pos:pos+2];pos+=2;x+=(a>>1)^-(a&1);y+=(b>>1)^-(b&1)
            # Permit the producer's one-tile buffer, not arbitrary geometry.
            check(-extent<=x<=2*extent and -extent<=y<=2*extent)
            result.append((x,y))
        return result
    def lonlat(p):
        fx=(tx+p[0]/extent)/n;fy=(ty+p[1]/extent)/n
        # A buffered geometry that crosses the global wrap needs clipping/
        # wrap-aware topology, which this first native-XYZ profile rejects.
        check(0<=fx<=1 and 0<=fy<=1)
        return [fx*360-180, math.degrees(math.atan(math.sinh(math.pi*(1-2*fy))))]
    if typ==1:
        points=read_points(take(1));check(pos==len(cmds))
        ll=[lonlat(p) for p in points]
        return {'type':'Point','coordinates':ll[0]} if len(ll)==1 else {'type':'MultiPoint','coordinates':ll}
    check(typ in (2,3));parts=[]
    while pos<len(cmds):
        points=read_points(take(1,1));points+=read_points(take(2))
        if typ==3:
            check(len(points)>=3);take(7,1);points.append(points[0]);check(len(points)<=10001)
            area=sum(a[0]*b[1]-b[0]*a[1] for a,b in zip(points,points[1:]));check(area!=0)
            ring=[lonlat(p) for p in points]
            if area>0:parts.append([ring])
            else:check(bool(parts));parts[-1].append(ring)
        else:
            check(len(points)>=2);parts.append([lonlat(p) for p in points])
    check(bool(parts))
    if typ==2:return {'type':'LineString','coordinates':parts[0]} if len(parts)==1 else {'type':'MultiLineString','coordinates':parts}
    return {'type':'Polygon','coordinates':parts[0]} if len(parts)==1 else {'type':'MultiPolygon','coordinates':parts}


def decode(blob, requested, fields, z,x,y, preserve_identity=False):
    pbf=uncompressed(blob);selected=None;layer_count=0;names=set()
    for f,w,value in proto(pbf,128):
        if f!=3:continue
        check(w==2 and layer_count<64);layer_count+=1
        # Inspect layer name and fields without storing decoded geometry for
        # unrelated internal layers. Each message is bounded by the tile.
        name=None
        for lf,lw,lv in proto(value):
            if lf==1:check(name is None and lw==2);name=text(lv,128)
        check(name is not None and name not in names);names.add(name)
        if name==requested:selected=value
    features=[]
    if selected is None:return {'type':'FeatureCollection','features':features}
    version=None;extent=None;keys=[];vals=[];raw_features=[]
    for f,w,v in proto(selected):
        if f==15:check(version is None and w==0);version=v
        elif f==5:check(extent is None and w==0 and 1<=v<=MAX_EXTENT);extent=v
        elif f==3:check(w==2 and len(keys)<512);keys.append(text(v,128))
        elif f==4:check(w==2 and len(vals)<MAX_FEATURES);vals.append(v)
        elif f==2:check(w==2 and len(raw_features)<MAX_FEATURES);raw_features.append(v)
    check(version==2 and len(keys)==len(set(keys)))
    extent=extent or 4096;budget=[MAX_VERTICES]
    for raw in raw_features:
        typ=None;tags=[];cmd=None
        for f,w,v in proto(raw,16):
            if f==2:check(w==2 and not tags);tags=packed(v,1024)
            elif f==3:check(w==0 and typ is None);typ=v
            elif f==4:check(w==2 and cmd is None);cmd=packed(v,MAX_VERTICES*3)
        check(typ in (1,2,3) and cmd is not None and len(tags)%2==0)
        props={};feature_keys=set()
        for ki,vi in zip(tags[::2],tags[1::2]):
            check(ki<len(keys) and vi<len(vals) and ki not in feature_keys);feature_keys.add(ki)
            key=keys[ki]
            if key not in fields:continue
            v=scalar(vals[vi]);kind='Boolean' if type(v) is bool else 'String' if type(v) is str else 'Number'
            check(kind==fields[key]);props[key]=v
        g=geometry(typ,cmd,extent,z,x,y,budget)
        feature={'type':'Feature','geometry':g,'properties':props}
        if preserve_identity and '_snapshot_id' in props:feature['id']=props['_snapshot_id']
        features.append(feature)
    return {'type':'FeatureCollection','features':features}


def main(mode, path, layer, fields, *coordinates):
    db=open_archive(path)
    try:
        meta=metadata(db,layer,json.loads(fields))
        if mode=='inspect':
            check(not coordinates);result=meta
        else:
            check(mode=='tile' and len(coordinates)==3)
            z,x,y=map(int,coordinates);check(meta['min_zoom']<=z<=meta['max_zoom'] and 0<=x<1<<z and 0<=y<1<<z)
            rows=db.execute('SELECT tile_data FROM tiles WHERE zoom_level=? AND tile_column=? AND tile_row=? LIMIT 2',(z,x,(1<<z)-1-y)).fetchall()
            check(len(rows)<=1)
            if meta.get('sealed',False):
                check(any(r[0]==z and r[1]<=x<=r[2] and r[3]<=y<=r[4] for r in meta['ranges']))
                check(len(rows)==1)
            result=decode(rows[0][0],layer,meta['fields'],z,x,y,meta.get('sealed',False)) if rows else {'type':'FeatureCollection','features':[]}
        raw=json.dumps(result,allow_nan=False,ensure_ascii=False,separators=(',',':')).encode('utf-8');check(len(raw)<=MAX_OUTPUT)
        sys.stdout.buffer.write(raw)
    finally:db.close()

if __name__=='__main__':
    main(*sys.argv[1:])
