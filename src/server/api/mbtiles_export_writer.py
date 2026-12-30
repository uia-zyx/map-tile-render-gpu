"""Private subprocess: one indexed MBTiles writer, fixed binary tile framing."""
import json
import os
import shutil
import sqlite3
import struct
import sys


def require(condition):
    if not condition:
        raise ValueError("MBTiles export limit or framing failure")


def write_archive(path, stream):
    data = json.loads(stream.readline(256 * 1024))
    total = data["total"]
    byte_limit = data["max_bytes"]
    reserve = data["reserve"]
    metadata = data["metadata"]
    require(isinstance(total, int) and total > 0 and byte_limit >= 4096)
    require(not os.path.exists(path) and shutil.disk_usage(os.path.dirname(path)).free > reserve + 4096)
    db = sqlite3.connect(path)
    try:
        # Fixed format, private staging; never run caller-supplied SQL.
        db.execute("PRAGMA journal_mode=DELETE")
        db.execute("PRAGMA synchronous=FULL")
        db.execute("PRAGMA cache_size=-4096")
        db.execute("PRAGMA temp_store=MEMORY")
        db.execute("PRAGMA page_size=4096")
        db.execute(f"PRAGMA max_page_count={byte_limit // 4096}")
        db.executescript("""
            CREATE TABLE metadata(name TEXT NOT NULL, value TEXT NOT NULL);
            CREATE UNIQUE INDEX metadata_name ON metadata(name);
            CREATE TABLE tiles(zoom_level INTEGER NOT NULL, tile_column INTEGER NOT NULL,
                tile_row INTEGER NOT NULL, tile_data BLOB NOT NULL);
            CREATE UNIQUE INDEX tile_index ON tiles(zoom_level,tile_column,tile_row);
        """)
        db.executemany("INSERT INTO metadata VALUES (?,?)", metadata.items())
        db.commit()
        stored = 0
        for i in range(total):
            h = stream.read(16)
            require(len(h) == 16)
            z, x, y, n = struct.unpack(">IIII", h)
            require(z <= 22 and x < (1 << z) and y < (1 << z) and (n == 0 or 20 <= n <= 2 * 1024 * 1024))
            if n:
                require(shutil.disk_usage(os.path.dirname(path)).free > reserve + n * 2 + 8 * 1024 * 1024)
                tile = stream.read(n)
                require(len(tile) == n and tile[:2] == b"\x1f\x8b")
                # MBTiles 1.3 stores TMS rows; XYZ is only the producer API.
                db.execute("INSERT INTO tiles VALUES (?,?,?,?)", (z, x, (1 << z) - 1 - y, tile))
                stored += 1
            if i % 64 == 63:
                db.commit()
                require(shutil.disk_usage(os.path.dirname(path)).free > reserve + 8 * 1024 * 1024)
        require(stream.read(1) == b"")
        db.commit()
        require(db.execute("SELECT COUNT(*) FROM tiles").fetchone()[0] == stored)
        require(db.execute("PRAGMA quick_check").fetchall() == [("ok",)])
    finally:
        db.close()
    require(os.path.getsize(path) <= byte_limit)


if __name__ == "__main__":
    try:
        write_archive(sys.argv[1], sys.stdin.buffer)
    except Exception:
        # No local paths, caller data or SQL in logs.
        sys.exit(1)
