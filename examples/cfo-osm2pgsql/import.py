"""One snapshot, explicit digest, no drop/append/overwrite on an occupied DB."""
import hashlib
import json
from datetime import datetime
import tempfile
import os
from pathlib import Path
import re
import subprocess
import psycopg2
from psycopg2 import sql

HERE = Path(__file__).parent

def required_int(name, lo, hi):
    val = int(os.environ[name])
    if not lo <= val <= hi:
        raise ValueError(f"{name} must be in [{lo}, {hi}]")
    return str(val)

def publish_provenance(source, expected):
    """Only after the exact digest is verified and DB is ready. Missing
    header date stays null; source state or publication date is not guessed."""
    timestamp = None
    try:
        raw = subprocess.check_output(["osmium", "fileinfo", "-g",
                                       "header.option.osmosis_replication_timestamp", str(source)],
                                      text=True, stderr=subprocess.DEVNULL, timeout=15).strip()
        if re.fullmatch(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z", raw):
            datetime.fromisoformat(raw.replace("Z", "+00:00"))
            timestamp = raw
    except (OSError,ValueError,subprocess.SubprocessError):
        pass
    payload = {"source_id":"cfo","sha256":expected,"pbf_bytes":source.stat().st_size,
               "replication_timestamp":timestamp,"timestamp_basis":"PBF replication header",
               "import_method":"osm2pgsql 2.1.1 Flex / PostGIS"}
    target=Path("/provenance/source.json")
    tmp=None
    try:
        with tempfile.NamedTemporaryFile(mode="w",encoding="utf-8",dir=target.parent,delete=False) as out:
            tmp=Path(out.name);json.dump(payload,out,ensure_ascii=False);out.write("\n")
        tmp.chmod(0o644);tmp.replace(target)
        print("Verified source provenance",json.dumps(payload),flush=True)
    except OSError as exc:
        if tmp:tmp.unlink(missing_ok=True)
        print("Source provenance unavailable:",type(exc).__name__,flush=True)

def main():
    source = Path("/data/source.osm.pbf")
    expected = os.environ["OSM_SHA256"].lower()
    password = os.environ["MAP_READER_PASSWORD"]
    if not re.fullmatch(r"[a-f0-9]{64}", expected):
        raise ValueError("OSM_SHA256 must identify the verified input snapshot")
    # Keep libpq connection-string interpolation unambiguous in Compose.
    if not re.fullmatch(r"[A-Za-z0-9_-]{20,128}", password):
        raise ValueError("Use a random 20–128 character reader password (letters, digits, _ or -)")
    cache = required_int("OSM_CACHE_MB", 64, 65536)
    threads = required_int("OSM_THREADS", 1, 64)
    with source.open("rb") as stream:
        actual = hashlib.file_digest(stream, "sha256").hexdigest()
    if actual != expected:
        raise ValueError("PBF SHA256 mismatch; nothing imported")
    # A dedicated connection holds the advisory lock across the separate
    # osm2pgsql process. The persistent marker blocks recovery by overwrite
    # even if the importer is killed after osm2pgsql commits partial state.
    with psycopg2.connect("") as conn:
        with conn.cursor() as cur:
            cur.execute("SELECT pg_try_advisory_lock(726592031)")
            if not cur.fetchone()[0]:
                raise RuntimeError("another importer is active")
            cur.execute("SELECT to_regclass('cfo_meta.import_state')")
            if cur.fetchone()[0]:
                cur.execute("SELECT sha256,status FROM cfo_meta.import_state")
                if cur.fetchall() == [(expected, "ready")]:
                    publish_provenance(source, expected)
                    print("SKIP: verified snapshot already imported; database unchanged", flush=True)
                    return
                raise RuntimeError("Existing snapshot differs or incomplete import; choose a NEW database volume, preserve old volume")
            cur.execute((HERE / "empty-query.sql").read_text())
            if not cur.fetchone()[0]:
                raise RuntimeError("Database is not an empty dedicated example database; no changes")
            cur.execute("CREATE SCHEMA cfo_raw; CREATE SCHEMA cfo_middle; CREATE SCHEMA cfo_meta; CREATE SCHEMA map_cfo;"
                        "REVOKE ALL ON SCHEMA cfo_raw,cfo_middle,cfo_meta,map_cfo FROM PUBLIC;"
                        "CREATE TABLE cfo_meta.import_state(sha256 text PRIMARY KEY,status text NOT NULL CHECK(status IN ('importing','ready')))")
            cur.execute("INSERT INTO cfo_meta.import_state VALUES (%s,'importing')", (expected,))
            conn.commit()
            version = subprocess.check_output(["osm2pgsql", "--version"], stderr=subprocess.STDOUT, text=True)
            print(version, flush=True)
            if not re.search(r"\b2\.1\.1\b", version):
                raise RuntimeError("Unexpected osm2pgsql version")
            subprocess.run(["osm2pgsql","--create","--slim","--middle-schema=cfo_middle",
                            "--output=flex","--style=/app/flex.lua","--cache="+cache,
                            "--number-processes="+threads,str(source)], check=True)
            cur.execute((HERE / "render.sql").read_text())
            cur.execute(sql.SQL("CREATE ROLE cfo_reader LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION PASSWORD {}").format(sql.Literal(password)))
            cur.execute("ALTER ROLE cfo_reader SET default_transaction_read_only TO on;"
                        "GRANT USAGE ON SCHEMA map_cfo TO cfo_reader;"
                        "GRANT SELECT ON ALL TABLES IN SCHEMA map_cfo TO cfo_reader;"
                        "UPDATE cfo_meta.import_state SET status='ready'")
            conn.commit()
            publish_provenance(source, expected)
            print("Ready: indexed cartographic layers, private raw OSM and slim middle tables retained", flush=True)

if __name__ == "__main__":
    main()
