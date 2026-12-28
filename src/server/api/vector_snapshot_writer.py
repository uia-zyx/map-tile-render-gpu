"""Private bounded snapshot writer; composed with the existing strict MVT reader.
Input is an internal JSON-lines stream, not a public upload or SQL interface."""
import base64
import gzip
import os
import shutil

RESERVE=5120*1024**2
MAX_ARCHIVE=8*1024**3

def write_snapshot(path):
    head=json.loads(sys.stdin.readline())
    expected=head['tiles']
    check(type(expected) is int and 0<expected<=100000)
    names={l['id']:l['fields'] for l in head['layers']}
    check(0<len(names)<=64)
    target=pathlib.Path(path)
    check(not target.exists() and target.suffix=='.mbtiles' and shutil.disk_usage(target.parent).free>RESERVE)
    ranges=head['ranges'];covered=sum((r[2]-r[1]+1)*(r[4]-r[3]+1) for r in ranges)
    check(covered==expected and len(ranges)==head['max_zoom']-head['min_zoom']+1)
    db=sqlite3.connect(target)
    count=0;written=0
    try:
        db.execute('PRAGMA journal_mode=DELETE')
        db.execute('PRAGMA synchronous=FULL')
        db.executescript('CREATE TABLE metadata(name TEXT PRIMARY KEY,value TEXT NOT NULL); CREATE TABLE tiles(zoom_level INTEGER NOT NULL,tile_column INTEGER NOT NULL,tile_row INTEGER NOT NULL,tile_data BLOB NOT NULL, PRIMARY KEY(zoom_level,tile_column,tile_row));')
        db.execute('BEGIN IMMEDIATE')
        for raw in sys.stdin:
            check(len(raw)<=12*1024**2)
            v=json.loads(raw);z,x,y=v['z'],v['x'],v['y']
            check(0<=z<=22 and 0<=x<1<<z and 0<=y<1<<z)
            check(any(r[0]==z and r[1]<=x<=r[2] and r[3]<=y<=r[4] for r in ranges))
            blob=base64.b64decode(v['pbf'],validate=True)
            check(len(blob)<=MAX_PBF and set(v['counts'])==set(names))
            # Standards-compliant gzip MVT, including an explicit empty tile.
            packed_data=gzip.compress(blob,mtime=0)
            check(0<len(packed_data)<=MAX_BLOB)
            for name,fields in names.items():
                decoded=decode(packed_data,name,fields,z,x,y,True)
                check(len(decoded['features'])==v['counts'][name])
                # Identity must survive clipping and all attributes are typed.
                check(all('_snapshot_id' in f['properties'] for f in decoded['features']))
                check(len(json.dumps(decoded,allow_nan=False,ensure_ascii=False,separators=(',',':')).encode())<=MAX_OUTPUT)
            written+=len(packed_data)
            check(written<MAX_ARCHIVE-64*1024**2 and shutil.disk_usage(target.parent).free>RESERVE)
            db.execute('INSERT INTO tiles VALUES(?,?,?,?)',(z,x,(1<<z)-1-y,packed_data))
            count+=1
            if count%128==0: db.commit();db.execute('BEGIN IMMEDIATE')
        check(count==expected)
        bounds=head['bounds']
        md={'name':head['name'],'format':'pbf','scheme':'tms','type':'overlay','version':'1.0','minzoom':str(head['min_zoom']),'maxzoom':str(head['max_zoom']),'bounds':','.join(map(str,bounds)),
            'json':json.dumps({'vector_layers':head['layers']},ensure_ascii=False,separators=(',',':')),
            'rustmap_snapshot':json.dumps({'complete':True,'revision':head['revision'],'ranges':head['ranges'],'tile_count':count},separators=(',',':'))}
        db.executemany('INSERT INTO metadata VALUES(?,?)',md.items());db.commit()
        check(db.execute('PRAGMA quick_check').fetchone()==('ok',))
    finally:db.close()
    check(target.stat().st_size<=MAX_ARCHIVE)
    with target.open('rb') as f:os.fsync(f.fileno())
