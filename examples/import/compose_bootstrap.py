#!/usr/bin/env python3
"""One-shot Compose startup. Reuse unchanged committed data; switch only to a selected local PBF.

Explicit import (manual argument) retains the existing checked staging and cutover.
No host Python, no Docker socket, and no direct database volume access are needed.
"""
from __future__ import annotations
import hashlib
import base64
import binascii
import unicodedata
import importlib
import json
import os
from pathlib import Path
import re
import sys
import subprocess
import tempfile
import time

# The shipped importer and static asset helper are container-local modules.
importer = importlib.import_module("import")
import example_store

INPUT_DIR = Path("/data")
SHARED_STORE = Path("/shared-store")
REPO = Path("/repo")
BOOTSTRAP_LOCK = 726592031
MANIFEST_LIMIT = 16 * 1024**2

def _safe_regular(path, max_bytes):
    importer.regular(path, max_bytes)
    return path

def _check_tree(folder):
    # Inspect path entries, never open PBF snapshots. The renderer rejects
    # symlinks too; validate before authorizing a skip.
    count = 0
    for root, dirs, files in os.walk(folder, followlinks=False):
        for name in dirs + files:
            count += 1
            if count > 10_000:
                raise RuntimeError("Managed generation inventory too large to validate")
            if (Path(root) / name).is_symlink():
                raise RuntimeError("Managed generation contains a symlink; preserve store")

def validate_generation(cur, state,check_active_pointer=True):
    g=state["generation"]
    folder=importer.generation_path(g)
    if state.get("storage","postgis")!="postgis":
        raise RuntimeError("Different source storage generation; preserve it and use its explicit maintenance path")
    active=importer.ROOT/"active"
    if check_active_pointer and (not active.is_file() or active.is_symlink() or active.stat().st_size>32 or active.read_text().strip()!=g):
        raise RuntimeError("Database and active pointer differ; preserve existing generation")
    importer.verified_auto_state(cur,state,folder,allow_legacy_layout=True)
    _check_tree(folder)
    digest=_safe_regular(folder/"source.sha256",1024).read_text().strip()
    if not re.fullmatch(r"[a-f0-9]{64}",digest) or state["snapshot"]["sha256"]!=digest:
        raise RuntimeError("Managed source digest metadata differs")
    source=json.loads(_safe_regular(folder/"source.json",MANIFEST_LIMIT).read_text())
    registry=json.loads(_safe_regular(folder/"dem-registry.json",MANIFEST_LIMIT).read_text())
    if source.get("sha256")!=digest or not isinstance(registry,list):
        raise RuntimeError("Managed source/DEM provenance differs")
    ledger=state.get("artifacts")
    config=folder/"style"/"config.json"
    legacy=not (folder/"style").is_dir() and (folder/"config.json").is_file()
    if legacy:
        if ledger is not None:
            raise RuntimeError("Legacy layout conflicts with committed artifact ledger; preserve generation")
        config=folder/"config.json"
    style=json.loads(_safe_regular(config,MANIFEST_LIMIT).read_text())
    if not isinstance(style.get("layers"),list) or not style["layers"]:
        raise RuntimeError("Missing or invalid renderer style")
    tables=style["catalog"]["sources"][0]["tables"]
    if {t["table"] for t in tables}!={"planet_osm_polygon","planet_osm_line","planet_osm_point"} or any(
        t["schema"]!=importer.schemas(g)[3] for t in tables):
        raise RuntimeError("Renderer style does not select the committed generation")
    contour_tables=importer.contour_store.names(state["terrain"])
    if contour_tables:
        expected_tables={(id,importer.schemas(g)[2],table,"way") for id,table in contour_tables.items()}
        sources=[source for source in style["catalog"]["sources"] if source["id"]=="regional-terrain"]
        if len(sources)!=1 or sources[0].get("dsn_env")!="MAP_REGION_DSN" or {
            (t["id"],t["schema"],t["table"],t["geometry_column"]) for t in sources[0]["tables"]}!=expected_tables:
            raise RuntimeError("Renderer contour sources do not select the committed generation")
        if ledger is None:raise RuntimeError("Indexed contour generation requires its artifact ledger")
    # Verify derived artifacts without re-reading the committed OSM snapshot,
    # regenerating terrain, or opening the input PBF. Older manifests have no
    # artifact ledger and remain readable after metadata/inventory checks.
    expected=importer.artifact_paths(state["terrain"])
    if ledger is not None:
        if not isinstance(ledger,dict) or set(ledger)!=set(expected):
            raise RuntimeError("Managed artifact ledger differs")
        deadline=time.monotonic()+900
        for name,limit in expected.items():
            entry=ledger[name]
            if not isinstance(entry,dict) or type(entry.get("bytes")) is not int or entry["bytes"]<=0 or not isinstance(entry.get("sha256"),str) or not re.fullmatch(r"[a-f0-9]{64}",entry["sha256"]):
                raise RuntimeError("Invalid managed artifact ledger")
            importer.validate_artifact(folder/name,name,limit,ledger,deadline)
    elif not legacy:
        for name,limit in expected.items():
            _safe_regular(folder/name,limit)
    password=os.environ["MAP_READER_PASSWORD"]
    cur.execute("SELECT rolname,rolsuper,rolcreaterole,rolcreatedb,rolreplication FROM pg_roles WHERE rolname='region_reader'")
    role=cur.fetchone()
    if not role or any(role[1:]):
        raise RuntimeError("Managed read-only database role missing or privileged; explicit repair required")
    # Probe the configured password without calling the importer role-creation
    # routine. Startup validation must never change existing privileges.
    reader=importer.psycopg2.connect(user="region_reader",password=password,connect_timeout=15)
    try:
        with reader.cursor() as probe:
            probe.execute("SELECT 1")
            if probe.fetchone()[0]!=1:raise RuntimeError("Managed reader probe failed")
    finally:reader.close()
    managed=[(importer.schemas(g)[3],("planet_osm_polygon","planet_osm_line","planet_osm_point"))]
    if contour_tables:managed.append((importer.schemas(g)[2],contour_tables.values()))
    for schema,tables in managed:
        cur.execute("SELECT has_schema_privilege('region_reader',%s,'USAGE'),has_schema_privilege('region_reader',%s,'CREATE')",(schema,schema))
        usage,create=cur.fetchone()
        if not usage or create:
            raise RuntimeError("Managed read-only schema privilege differs")
        for table in tables:
            relation=schema+"."+table
            cur.execute("""SELECT has_table_privilege('region_reader',%s,'SELECT'),
                           has_table_privilege('region_reader',%s,'INSERT,UPDATE,DELETE,TRUNCATE')""",(relation,relation))
            read,write=cur.fetchone()
            if not read or write:
                raise RuntimeError("Managed read-only relation privilege differs")
    return g

def committed_generation():
    """Return a fully validated existing generation, or None for a truly empty store."""
    root=importer.ROOT
    if not root.is_dir() or root.is_symlink() or not os.access(root,os.W_OK):
        raise RuntimeError("Generation store missing or not writable; set MAP_UID/MAP_GID to the owner")
    conn=importer.psycopg2.connect("",connect_timeout=15)
    try:
        with conn.cursor() as cur:
            cur.execute("SELECT pg_try_advisory_lock(%s)",(BOOTSTRAP_LOCK,))
            if not cur.fetchone()[0]:
                raise RuntimeError("Another importer is active; wait for its completion")
            # read_state validates the control marker and staged list. Its
            # temporary first-time control tables are rolled back before the
            # actual importer takes its own lock and commits them.
            state=importer.read_state(cur)
            if state is None:
                if any(p.name not in (".gitkeep",".keep") and not (p.name==".dem-cache" and p.is_dir() and not p.is_symlink()) for p in root.iterdir()):
                    raise RuntimeError("Database is empty but generation store is not; preserve both and inspect")
                conn.rollback()
                return None
            g=validate_generation(cur,state)
            conn.rollback()
            return g
    finally:
        # Release advisory lock deterministically before starting import.main.
        conn.close()

def _basename(name):
    if not isinstance(name,str) or not name.endswith(".osm.pbf") or len(name)>240 or name in (".","..") or "/" in name or "\\" in name or "\x00" in name:
        raise RuntimeError("MAP_PBF_FILE must be a basename ending in .osm.pbf")
    return name

def store_selection_id():
    return os.environ.get("MAP_PBF_STORE_ID", "")


def shared_pbf_path(encoded):
    """Resolve only the same safe Store namespace used by Studio.

    URL-safe base64 represents UTF-8 bytes, not a shell command or host path.
    No path is accepted from a user-controlled mount root. Every component
    must exist, not be a symlink, and have the expected file/directory kind.
    """
    if not isinstance(encoded,str) or not re.fullmatch(r"[A-Za-z0-9_-]{1,1384}",encoded):
        raise RuntimeError("Invalid Store PBF selection")
    try:
        raw=base64.b64decode(encoded+"="*((-len(encoded))%4),altchars=b"-_",validate=True)
        token=raw.decode("utf-8")
        if base64.urlsafe_b64encode(raw).decode().rstrip("=")!=encoded:raise ValueError("noncanonical")
    except (UnicodeError,ValueError,binascii.Error):
        raise RuntimeError("Invalid Store PBF selection") from None
    if not token.startswith("store:") or len(raw)>1030:
        raise RuntimeError("Invalid Store PBF selection")
    parts=token[6:].split("/")
    if not (2<=len(parts)<=17 and parts[0] in ("vector","raster","data")
            and parts[-1].lower().endswith(".pbf")):
        raise RuntimeError("Invalid Store PBF selection")
    root=SHARED_STORE
    if not root.is_dir() or root.is_symlink() or root.resolve()!=root:
        raise RuntimeError("Shared Store is unavailable")
    path=root
    for i,part in enumerate(parts):
        if not part or part.startswith(".") or len(part.encode("utf-8"))>255 or any(unicodedata.category(c)=="Cc" or c in '/\\:%?#' for c in part):
            raise RuntimeError("Invalid Store PBF selection")
        path=path/part
        if path.is_symlink() or not (path.is_file() if i==len(parts)-1 else path.is_dir()) or path.resolve()!=path:
            raise RuntimeError("Selected Store PBF is unavailable or unsafe")
    return path


def selected_path(allow_placeholder_fallback=True):
    if store_selection_id():
        return shared_pbf_path(store_selection_id())
    return INPUT_DIR/resolve_input_name(allow_placeholder_fallback=allow_placeholder_fallback)


def check_store_selection():
    """Preflight before stopping the renderer; no database or asset writes."""
    source=shared_pbf_path(store_selection_id())
    limit=importer.bounded_int(os.environ.get("OSM_MAX_PBF_GIB","2"),"OSM_MAX_PBF_GIB",1,importer.MAX_PBF_GIB)*importer.GIB
    size=importer.regular(source,limit)
    before=input_identity(source)
    # Header-only check is cheap even for a very large PBF. The full import
    # still verifies digest, object order, bounds, resource capacity and rows.
    result=subprocess.run(["osmium","fileinfo","-j",str(source)],capture_output=True,timeout=30)
    if result.returncode or len(result.stdout)>1024*1024:
        raise RuntimeError("Selected Store file is not a valid OSM PBF header")
    info=json.loads(result.stdout)
    if info.get("file",{}).get("format")!="PBF" or info.get("header",{}).get("with_history") is not False or before!=input_identity(source):
        raise RuntimeError("Selected Store file must be a stable current OSM PBF snapshot")
    print("Store PBF header checked:",size,"bytes",flush=True)


def legacy_placeholder(path):
    """Recognize only the retired implicit default's empty bind artifact.

    Never remove it, follow symlinks, or silently substitute an explicit file.
    """
    if path.is_symlink():return False
    if path.is_dir():return not any(path.iterdir())
    return path.is_file() and path.stat().st_size==0


def legacy_direct_import():
    """Keep the explicit legacy maintenance/fixture path, not implicit startup."""
    old=os.environ.get("RMS_LEGACY_OSM_PBF","").strip().replace("\\","/")
    selected=os.environ.get("MAP_PBF_FILE","").strip()
    default_names={"./store/vector/region.osm.pbf","store/vector/region.osm.pbf"}
    return bool(old) and not selected and not store_selection_id() and (
        old not in default_names or os.environ.get("IMPORT_MODE","auto")!="auto")


def resolve_input_name(allow_placeholder_fallback=True):
    explicit=os.environ.get("MAP_PBF_FILE","").strip()
    legacy=os.environ.get("RMS_LEGACY_OSM_PBF","").strip().replace("\\","/")
    default_legacy={"","./store/vector/region.osm.pbf","store/vector/region.osm.pbf",
                    "./store/vector/"+example_store.DEFAULT_NAME,"store/vector/"+example_store.DEFAULT_NAME}
    if explicit:
        name=_basename(explicit)
        # Tracked defaults may coexist with a new explicit override. Two
        # different operator-selected paths must not silently pick one.
        if legacy not in default_legacy and (os.environ.get("RMS_PBF_CUSTOM_DIR","") or legacy not in ("./store/vector/"+name,"store/vector/"+name)):
            raise RuntimeError("Conflicting custom OSM_PBF and MAP_PBF_FILE; remove the legacy override")
        return name
    if os.environ.get("RMS_PBF_CUSTOM_DIR",""):
        raise RuntimeError("Set MAP_PBF_FILE when using MAP_PBF_DIRECTORY")
    if legacy:
        prefix=next((p for p in ("./store/vector/","store/vector/") if legacy.startswith(p)),None)
        if prefix is None:
            raise RuntimeError("For a custom host OSM_PBF set MAP_PBF_DIRECTORY and MAP_PBF_FILE")
        name=_basename(legacy[len(prefix):])
        # Preserve the old example's default file, but if absent use the
        # reviewed immutable default rather than an arbitrary latest URL.
        if name=="region.osm.pbf":
            old=INPUT_DIR/name
            if (not old.exists() and not old.is_symlink()) or (allow_placeholder_fallback and legacy_placeholder(old)):
                if old.exists():print("Ignoring empty retired default placeholder region.osm.pbf; existing path preserved",flush=True)
                return example_store.DEFAULT_NAME
        return name
    # Keep a user-provided legacy default when it already exists.
    old=INPUT_DIR/"region.osm.pbf"
    if old.exists() or old.is_symlink():
        if allow_placeholder_fallback and legacy_placeholder(old):
            print("Ignoring empty retired default placeholder region.osm.pbf; existing path preserved",flush=True)
        else:return "region.osm.pbf"
    return example_store.DEFAULT_NAME

def prepare_input(allow_download):
    if not store_selection_id() and (not INPUT_DIR.is_dir() or INPUT_DIR.is_symlink()):
        raise RuntimeError("PBF directory is missing or invalid")
    source=selected_path(allow_placeholder_fallback=allow_download)
    if store_selection_id():allow_download=False
    if source.is_symlink():
        raise RuntimeError("PBF symlink is not allowed")
    if not source.exists():
        if not allow_download or source.name!=example_store.DEFAULT_NAME:
            raise RuntimeError("Selected PBF is missing; place it in MAP_PBF_DIRECTORY")
        example_store.download_default_to(source)
    if not source.is_file() or source.is_symlink():
        raise RuntimeError(f"Selected PBF {source.name} is not a file; put a nonempty .osm.pbf in MAP_PBF_DIRECTORY, not a directory")
    if source.stat().st_size==0:
        raise RuntimeError(f"Selected PBF {source.name} has 0 bytes; existing path preserved; provide the complete .osm.pbf")
    if source.name==example_store.DEFAULT_NAME:
        # Even a manually placed or race-winner pinned filename is checked
        # against the published exact byte count and checksum.
        if source.stat().st_size!=example_store.DEFAULT_BYTES:
            raise RuntimeError("Pinned PBF size mismatch; existing file preserved")
        digest=hashlib.md5(usedforsecurity=False)
        with source.open("rb") as f:
            while block:=f.read(1024*1024):digest.update(block)
        if digest.hexdigest()!=example_store.DEFAULT_MD5:
            raise RuntimeError("Pinned PBF checksum mismatch; existing file preserved")
    return source

# This cache is only a local input identity hint, not generation attestation.
# An unrecognized or missing hint triggers a bounded SHA256, never reimport
# based on the filename alone. A missing original file never blocks reuse.
def input_identity(path):
    if path.is_symlink() or not path.is_file():
        raise RuntimeError("Selected PBF must be a regular non-symlink file")
    st=path.stat(follow_symlinks=False)
    return {"name":path.name,"size":st.st_size,"mtime_ns":st.st_mtime_ns,
            "ctime_ns":st.st_ctime_ns,"inode":st.st_ino,"device":st.st_dev}

def selected_source(old):
    # Only an explicit MAP_PBF_FILE opts in to automatic region switching.
    # Older OSM_PBF configurations and a lost original remain startup-safe.
    if not os.environ.get("MAP_PBF_FILE","").strip() and not store_selection_id():
        return None,None,False,None
    source=selected_path()
    if not source.exists() and not source.is_symlink():
        print("Selected PBF absent; using existing validated region",flush=True)
        return None,None,False,None
    identity=input_identity(source)
    folder=importer.generation_path(old)
    digest=(folder/"source.sha256").read_text().strip()
    marker=folder/"compose-input.json"
    try:
        if not marker.is_symlink() and marker.is_file() and marker.stat().st_size<=4096:
            info=json.loads(marker.read_text())
            if info=={"input":identity,"sha256":digest}:
                expected=os.environ.get("OSM_SHA256","").strip().lower()
                if expected and expected!=digest:raise RuntimeError("Selected PBF SHA256 mismatch")
                return None,None,False,None
    except (OSError,ValueError,TypeError):
        pass
    # The native importer will enforce its own identical size/time limits.
    max_pbf=importer.bounded_int(os.environ.get("OSM_MAX_PBF_GIB","2"),"OSM_MAX_PBF_GIB",1,importer.MAX_PBF_GIB)*importer.GIB
    secs=importer.bounded_int(os.environ.get("OSM_JOB_TIMEOUT_SECS",str(importer.DEFAULT_JOB_SECS)),"OSM_JOB_TIMEOUT_SECS",60,importer.MAX_JOB_SECS)
    importer.regular(source,max_pbf)
    actual=importer.sha256(source,time.monotonic()+secs)
    if input_identity(source)!=identity:
        raise RuntimeError("Selected PBF changed during verification")
    expected=os.environ.get("OSM_SHA256","").strip().lower()
    if expected and expected!=actual:raise RuntimeError("Selected PBF SHA256 mismatch")
    if actual==digest:
        remember_input(old,source,identity)
        return None,None,True,None
    # Pin the checked input across the subsequent native scan and copy.
    return source,actual,True,identity

def remember_input(g,source,identity):
    try:
        if input_identity(source)!=identity:
            # A concurrent local file edit may not be marked as verified.
            return
    except (OSError,RuntimeError):
        return
    folder=importer.generation_path(g)
    digest=(folder/"source.sha256").read_text().strip()
    marker=folder/"compose-input.json"
    # A missing hint only costs another SHA256 on the next explicit startup;
    # neither hint write failure nor a changed source can invalidate the import.
    tmp=None
    try:
        with tempfile.NamedTemporaryFile(mode="w",dir=folder,prefix=".compose-input-",delete=False) as out:
            tmp=Path(out.name)
            json.dump({"input":identity,"sha256":digest},out)
        os.replace(tmp,marker)
    except OSError:
        print("Input identity hint unavailable; will verify on next selection",flush=True)
    finally:
        if tmp is not None and tmp.exists():tmp.unlink()


def reactivate_previous(expected,digest):
    """Reuse a previously committed selection, with DB-attested history."""
    conn=importer.psycopg2.connect("",connect_timeout=15)
    try:
        with conn.cursor() as cur:
            cur.execute("SELECT pg_try_advisory_lock(%s)",(BOOTSTRAP_LOCK,))
            if not cur.fetchone()[0]:raise RuntimeError("Another importer is active")
            current=importer.read_state(cur)
            if current is None or current["generation"]!=expected:
                raise RuntimeError("Active region changed during selection; retry startup")
            cur.execute("SELECT to_regclass('region_control.compose_history')")
            if not cur.fetchone()[0]:return None
            # A staged terrain recovery produces a new revision of the same
            # selected PBF, not an ambiguous independent region. Keep both
            # historical manifests (rollback provenance) but select the
            # validated successor when returning to this same digest.
            cur.execute("""SELECT h.manifest FROM region_control.compose_history h
                           WHERE h.manifest->'snapshot'->>'sha256'=%s AND h.generation<>%s
                           AND NOT EXISTS (SELECT 1 FROM region_control.compose_history n
                               WHERE n.manifest->>'dem_recovery_from'=h.generation
                               AND n.manifest->'snapshot'->>'sha256'=h.manifest->'snapshot'->>'sha256'
                               AND n.manifest->'terrain'->>'mode'='auto')
                           ORDER BY h.generation LIMIT 2""",(digest,expected))
            candidates=cur.fetchall()
            if not candidates:return None
            if len(candidates)!=1:
                raise RuntimeError("Ambiguous previously prepared region; explicit repair required")
            state=candidates[0][0]
            g=validate_generation(cur,state,check_active_pointer=False)
            if state["snapshot"]["sha256"]!=digest:raise RuntimeError("Stored source digest differs")
            cur.execute("""INSERT INTO region_control.compose_history(generation,manifest) VALUES(%s,%s)
                           ON CONFLICT(generation) DO UPDATE SET manifest=EXCLUDED.manifest""",(expected,importer.Json(current)))
            cur.execute("UPDATE region_control.active SET manifest=%s WHERE singleton",(importer.Json(state),))
            conn.commit()
            importer.publish_pointer(g)
            return g
    finally:conn.close()


def recover_automatic_relief(g):
    """One safe retry per startup; reuse only a verified single-source snapshot.

    Generation schemas/artifact ledgers are immutable and generation-scoped.
    Build a new generation instead of modifying the currently serving one.
    """
    if os.environ.get("DEM_MODE", "auto") != "auto" or os.environ.get("DEM_ACCEPT_COPERNICUS_LICENSE", "0") != "1":
        return False
    folder=importer.generation_path(g)
    state=json.loads(_safe_regular(folder/"manifest.json", MANIFEST_LIMIT).read_text())
    _,_,settings=importer.settings_from_env()
    terrain=state["terrain"]
    if not (importer.retry_previous_dem_licence(terrain,state["bbox"],settings) or importer.retry_previous_tile_cap(terrain,state["bbox"],settings)):
        return False
    # Do not silently change a selected extent, parser, source inventory or
    # other operator settings in a recovery of terrain only.
    old_settings=state.get("settings",{})
    if (len(state["inputs"])!=1 or state["inputs"][0]["sha256"]!=state["snapshot"]["sha256"]
            or any(settings[k]!=old_settings.get(k) for k in settings if k not in {"copernicus_license","max_tiles","download_max_bytes","render_mode"})):
        print("WARNING: automatic DEM recovery requires explicit maintenance for this snapshot/settings; prior generation preserved",flush=True)
        return False
    bbox=state["bbox"]
    configured=os.environ.get("REGION_BBOX","").strip()
    if configured and [float(x) for x in configured.split(",")]!=bbox:
        print("WARNING: automatic DEM recovery will not change the active extent; use explicit maintenance",flush=True)
        return False
    source=importer.snapshot_path(folder, importer.bounded_int(os.environ.get("OSM_MAX_PBF_GIB","2"),"OSM_MAX_PBF_GIB",1,importer.MAX_PBF_GIB)*importer.GIB)
    source_digest=state["snapshot"]["sha256"]
    # The guarded importer checks this digest before reusing committed metadata.
    env_keys=("IMPORT_MODE","OSM_SHA256","RMS_BOOTSTRAP_FIRST_ONLY","RMS_BOOTSTRAP_EXPECTED_GENERATION","RMS_BOOTSTRAP_DEM_RECOVERY","REGION_BBOX")
    saved={k:os.environ.get(k) for k in env_keys}
    try:
        importer.SOURCE=source
        os.environ.update(IMPORT_MODE="auto",OSM_SHA256=source_digest,RMS_BOOTSTRAP_EXPECTED_GENERATION=g,RMS_BOOTSTRAP_DEM_RECOVERY="1")
        os.environ.pop("RMS_BOOTSTRAP_FIRST_ONLY",None)
        if state.get("bbox_basis")=="explicit REGION_BBOX":os.environ["REGION_BBOX"]=",".join(map(str,bbox))
        print("STARTUP DEM RECOVERY: using committed PBF; staging real terrain and replacement generation, preserving previous data",flush=True)
        try:
            importer.main()
        except Exception as exc:
            if committed_generation()!=g:raise
            print(f"WARNING: automatic DEM recovery failed ({type(exc).__name__}: {exc}); retaining validated vector generation; no synthetic terrain",flush=True)
            return False
        new=committed_generation()
        if new is None or new==g:raise RuntimeError("DEM recovery did not publish a new validated generation")
        print("STARTUP DEM READY: new terrain generation validated; previous data preserved",flush=True)
        return True
    finally:
        for k,v in saved.items():
            if v is None:os.environ.pop(k,None)
            else:os.environ[k]=v

def main(argv=None):
    argv=list(sys.argv[1:] if argv is None else argv)
    if argv==["check-store"]:
        check_store_selection();return
    if argv not in ([],["manual"]):
        raise RuntimeError("Usage: importer [manual|check-store]; use explicit IMPORT_MODE=append/replace for maintenance")
    manual=argv==["manual"]
    if manual and store_selection_id():
        raise RuntimeError("Store selection uses independent region startup; manual append/replace is not allowed")
    old=committed_generation()
    stats=example_store.prepare_assets(REPO)
    print("Static example assets:",stats,flush=True)
    selected=None
    if old is not None and not manual:
        selected,checked,read_pbf,checked_identity=selected_source(old)
        if selected is None:
            if recover_automatic_relief(old):return
            suffix="selected PBF matches; no download or import" if read_pbf else "no PBF read, download or import"
            print("STARTUP SKIP: committed database and generation validated; "+suffix,flush=True)
            return
        print("New selected PBF; checking prepared regions, previous data and projects preserved",flush=True)
        os.environ["OSM_SHA256"]=checked
    # No download when an active region exists; an explicit local selection
    # can switch it, and an unavailable source remains a read-only startup.
    source=prepare_input(allow_download=old is None and not manual)
    if selected is not None and source!=selected:
        raise RuntimeError("Selected PBF changed during preparation")
    identity=input_identity(source)
    if selected is not None:
        if identity!=checked_identity:raise RuntimeError("Selected PBF changed after verification")
        reused=reactivate_previous(old,checked)
        if reused is not None:
            if committed_generation()!=reused:raise RuntimeError("Selected stored region failed final validation")
            remember_input(reused,source,identity)
            if recover_automatic_relief(reused):return
            print("STARTUP REUSE: previously committed selected PBF; no download or import",flush=True)
            return
        print("Staging an independent region; previous data and projects preserved",flush=True)
    importer.SOURCE=source
    os.environ.pop("RMS_BOOTSTRAP_EXPECTED_GENERATION",None)
    os.environ.pop("RMS_BOOTSTRAP_FIRST_ONLY",None)
    if not manual:
        os.environ["IMPORT_MODE"]="auto"
        if old is None:
            os.environ["RMS_BOOTSTRAP_FIRST_ONLY"]="1"
        else:
            os.environ["RMS_BOOTSTRAP_EXPECTED_GENERATION"]=old
    else:
        print("Explicit import requested; stop all renderers before cutover",flush=True)
    importer.main()
    g=committed_generation()
    if g is None:
        raise RuntimeError("Importer did not publish a validated generation")
    if not manual:remember_input(g,source,identity)
    print("STARTUP READY: validated regional generation",flush=True)

if __name__=="__main__":
    try:
        if os.environ.get("RMS_COMPAT_IMPORTER")=="1":
            if legacy_direct_import():
                # Explicit old OSM_PBF remains the read-only, maintenance-only
                # native invocation used by existing import scripts/CI.
                os.execv(sys.executable,[sys.executable,"/app/import.py",*sys.argv[1:]])
            INPUT_DIR=Path("/data-input")
        main()
    except Exception as exc:
        # Existing importer error contract: no SQL/credential dumps, preserve
        # the previous active pointer and stop dependent renderer startup.
        print("Example startup failed:",type(exc).__name__,str(exc),file=sys.stderr)
        sys.exit(1)
