"""One checked regional generation at a time; never append full PBFs via
osm2pgsql replication mode, never overwrite user-owned schemas or volumes.
"""
from __future__ import annotations
import json
import math
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import sys
import psycopg2
from psycopg2 import sql
from psycopg2.extras import Json
from regional_data import *

ROOT=Path("/generations")
SOURCE=Path("/data/source.osm.pbf")
SCHEMA_BASES=("region_raw","region_middle","region_meta","map_region")
MAGIC="map-tile-render-regional-v1"

def settings_from_env():
    e=os.environ
    mode=e.get("IMPORT_MODE","append")
    if mode not in ("append","replace"):raise ValueError("IMPORT_MODE must be append or replace")
    dm=e.get("DEM_MODE","auto")
    if dm not in ("auto","manual","off"):raise ValueError("DEM_MODE must be auto, manual or off")
    manual=e.get("DEM_FILE","")
    if manual and (Path(manual).name!=manual or manual in (".","..") or "/" in manual or "\\" in manual):
        raise ValueError("DEM_FILE must be a basename inside DEM_DIRECTORY")
    attribution=e.get("DEM_MANUAL_ATTRIBUTION","").strip()
    if dm=="manual" and (not manual or not attribution or len(attribution)>1024):
        raise ValueError("Manual DEM requires DEM_FILE and explicit attribution")
    p=Path("/manual-dem")/manual if dm=="manual" else None
    if p:regular(p,DEM_TOTAL_MAX_BYTES)
    return mode,p,{"dem_mode":dm,"copernicus_license":e.get("DEM_ACCEPT_COPERNICUS_LICENSE","0")=="1",
       "max_tiles":bounded_int(e.get("DEM_MAX_TILES","16"),"DEM_MAX_TILES",1,64),
       "resolution_m":bounded_int(e.get("DEM_RESOLUTION_M","30"),"DEM_RESOLUTION_M",30,1000),
       "contour_interval_m":bounded_int(e.get("DEM_CONTOUR_INTERVAL_M","20"),"DEM_CONTOUR_INTERVAL_M",5,1000),
       "manual_attribution":attribution,"manual_sha256":sha256(p) if p else None}

def schemas(g):
    if not GENERATION.fullmatch(g):raise ValueError("Invalid generation")
    return [s+"_"+g for s in SCHEMA_BASES]

def replaced(text,g):
    for base,new in zip(SCHEMA_BASES,schemas(g)):text=text.replace(base,new)
    return text

def generation_path(g):
    schemas(g)
    path=ROOT/g
    if path.is_symlink():raise RuntimeError("Managed generation directory may not be a symlink")
    return path

def snapshot_path(folder):
    # Existing managed named-volume layout is readable after an explicit copy.
    # No automatic migration or fallback to a different generation.
    if not folder.is_dir():
        raise RuntimeError("Active generation missing from host store; migrate the previous named volume or use a fresh database and store")
    vector=folder/"vector"
    if vector.is_symlink():raise RuntimeError("Managed vector directory may not be a symlink")
    path=vector/"source.osm.pbf" if vector.is_dir() else folder/"source.osm.pbf"
    regular(path,PBF_MAX_BYTES)
    return path

def publish_pointer(g):
    target=ROOT/"active"
    tmp=ROOT/(".active-"+secrets.token_hex(8))
    # The renderer consumes this single atomic, validated text pointer.
    with tmp.open("x") as f:f.write(g+"\n");f.flush();os.fsync(f.fileno())
    tmp.chmod(0o644);tmp.replace(target)

def configure_generation(g, folder, bbox, terrain):
    draft=json.loads((HERE/"config.json").read_text())
    w,s,e,n=bbox
    span=max(e-w,n-s)
    # Web Mercator display remains bounded even for polar/worldwide source extents.
    draft["view"]={"lon":(w+e)/2,"lat":max(-85.05112878,min(85.05112878,(s+n)/2)),"zoom":max(0,min(19,int(math.floor(math.log2(360/span)))) )}
    for table in draft["catalog"]["sources"][0]["tables"]:table["schema"]="map_region_"+g
    layers=[]
    # Relative paths are rooted at the generated style/config.json.
    # Only internally generated terrain and vector names are admitted here.
    for layer in draft["layers"]:
        path=layer.get("path","")
        if path.startswith("data/"):
            name=Path(path).name
            kind="raster" if name.endswith(".tif") else "vector"
            if not (folder/kind/name).is_file():continue
            layer["path"]="../"+kind+"/"+name
        elif path=="paper-background.geojson":
            layer["path"]="../vector/paper-background.geojson"
        if layer["id"]=="contours":layer["title"]+=f" · {terrain['contour_interval_m']} м"
        if layer["id"]=="index-contours":layer["title"]+=f" · {terrain['contour_interval_m']*5} м"
        layers.append(layer)
    draft["layers"]=layers
    if terrain["mode"]=="auto":draft["attribution"]+="; "+COPERNICUS_NOTICE
    elif terrain["mode"]=="manual":draft["attribution"]+="; "+terrain["sources"][0]["attribution"]
    elif terrain.get("requested_mode")=="auto":draft["attribution"]+="; Рельеф отключен автоматически (ограничения области или согласия; см. manifest.json и лог импорта)"
    write_json(folder/"style"/"config.json",draft)
    write_json(folder/"dem-registry.json", [{"id":"regional-dem","title":"Рельеф региона","path":"raster/dem.tif","target_epsg":terrain["target_epsg"]}] if terrain["mode"]!="off" else [])
    shutil.copyfile(HERE/"paper-background.geojson",folder/"vector"/"paper-background.geojson")

def inventory(cur,g):
    names=schemas(g)
    cur.execute("""SELECT n.nspname,c.relname,c.relkind::text
      FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
      WHERE n.nspname=ANY(%s) ORDER BY 1,2,3""",(names,))
    relations=[list(row) for row in cur.fetchall()]
    cur.execute("""SELECT n.nspname,p.proname,pg_get_function_identity_arguments(p.oid)
      FROM pg_proc p JOIN pg_namespace n ON n.oid=p.pronamespace WHERE n.nspname=ANY(%s) ORDER BY 1,2,3""",(names,))
    return {"relations":relations,"functions":[list(row) for row in cur.fetchall()]}

def cleanup_generation(conn,g,expected):
    """No CASCADE. Only exact recorded inventory, RESTRICT dependencies.
    Any mismatch preserves old artifacts and warns instead of deleting."""
    if expected is None:return False
    try:
        with conn.cursor() as cur:
            if inventory(cur,g)!=expected:
                print("Preserve modified old generation",g,flush=True);conn.rollback();return False
            relations=expected["relations"]
            # The known importer creates simple relations, primary/GiST indexes
            # and plain functions. Refuse newly unsupported relation types.
            if any(k not in ("r","i","S","t") for a,b,k in relations):
                conn.rollback();return False
            tables=[sql.SQL("{}.{}").format(sql.Identifier(a),sql.Identifier(b)) for a,b,k in relations if k=="r"]
            if tables:cur.execute(sql.SQL("DROP TABLE {} RESTRICT").format(sql.SQL(",").join(tables)))
            for a,b,k in relations:
                if k=="S":
                    cur.execute("SELECT to_regclass(%s)",(a+"."+b,))
                    if cur.fetchone()[0]:cur.execute(sql.SQL("DROP SEQUENCE {}.{} RESTRICT").format(sql.Identifier(a),sql.Identifier(b)))
            # Symbols/types come only from the fixed trusted SQL, not the PBF.
            functions=[sql.SQL("{}.{}({})").format(sql.Identifier(a),sql.Identifier(b),sql.SQL(args)) for a,b,args in expected["functions"]]
            if functions:cur.execute(sql.SQL("DROP FUNCTION {} RESTRICT").format(sql.SQL(",").join(functions)))
            cur.execute(sql.SQL("DROP SCHEMA {} RESTRICT").format(sql.SQL(",").join(map(sql.Identifier,schemas(g)))))
        conn.commit()
    except Exception as exc:
        conn.rollback();print("Preserve old generation with external dependencies:",type(exc).__name__,flush=True);return False
    folder=generation_path(g)
    if folder.is_dir() and not folder.is_symlink():shutil.rmtree(folder)
    return True

def read_state(cur):
    cur.execute("SELECT to_regclass('region_control.active')")
    if not cur.fetchone()[0]:
        cur.execute((HERE/"empty-query.sql").read_text())
        if not cur.fetchone()[0]:raise RuntimeError("Not an empty managed example database; no changes")
        cur.execute("""CREATE SCHEMA region_control;
          REVOKE ALL ON SCHEMA region_control FROM PUBLIC;
          CREATE TABLE region_control.active(singleton boolean PRIMARY KEY CHECK(singleton),magic text NOT NULL,manifest jsonb NOT NULL);
          CREATE TABLE region_control.staged(generation text PRIMARY KEY);
          INSERT INTO region_control.active VALUES(true,'map-tile-render-regional-v1','null'::jsonb);
          """)
        return None
    cur.execute("SELECT magic,manifest FROM region_control.active WHERE singleton")
    row=cur.fetchone()
    if not row or row[0]!=MAGIC:raise RuntimeError("Unrecognized managed database marker")
    cur.execute("SELECT generation FROM region_control.staged")
    if cur.fetchall():raise RuntimeError("Unfinished managed import; preserve volume and inspect staged generation before retry")
    state=row[1]
    if state is None:return None
    schemas(state["generation"])
    return state

def ensure_reader(cur,password):
    cur.execute("SELECT rolname,rolsuper,rolcreaterole,rolcreatedb,rolreplication FROM pg_roles WHERE rolname='region_reader'")
    role=cur.fetchone()
    if role:
        if any(role[1:]):raise RuntimeError("Unexpected privileged renderer reader")
        # Existing reader belongs to the dedicated example; do not silently
        # rotate credentials. Verify the submitted password separately.
        with psycopg2.connect(user="region_reader",password=password) as test:
            with test.cursor() as probe:probe.execute("SELECT 1")
    else:
        cur.execute(sql.SQL("CREATE ROLE region_reader LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION PASSWORD {}").format(sql.Literal(password)))
        cur.execute("ALTER ROLE region_reader SET default_transaction_read_only TO on")

def main():
    mode,manual,settings=settings_from_env()
    password=os.environ["MAP_READER_PASSWORD"]
    if not re.fullmatch(r"[A-Za-z0-9_-]{20,128}",password):raise ValueError("Use a random 20-128 character reader password (letters, digits, _ or -)")
    cache=bounded_int(os.environ.get("OSM_CACHE_MB","1024"),"OSM_CACHE_MB",64,65536)
    threads=bounded_int(os.environ.get("OSM_THREADS","4"),"OSM_THREADS",1,64)
    source=inspect_pbf(SOURCE,os.environ.get("OSM_SHA256",""))
    requested_bbox=os.environ.get("REGION_BBOX","").strip()
    override=None
    if requested_bbox:
        try: override=checked_bbox([float(x) for x in requested_bbox.split(",")])
        except (ValueError,TypeError) as exc:raise ValueError("REGION_BBOX must be west,south,east,north in WGS84") from exc
        actual=source["actual_node_bbox"]
        if not (actual[0]<=override[0]<override[2]<=actual[2] and actual[1]<=override[1]<override[3]<=actual[3]):
            raise ValueError("REGION_BBOX must be inside actual PBF node extent")
        source["region_bbox"]=override
        source["bbox_basis"]="operator override within verified actual node extent"
    print("Checked PBF:",json.dumps({"sha256":source["sha256"],"bytes":source["pbf_bytes"],"actual_node_bbox":source["actual_node_bbox"],"selected_bbox":source["region_bbox"],"bbox_basis":source["bbox_basis"],"mode":mode},ensure_ascii=False),flush=True)
    if not ROOT.is_dir() or ROOT.is_symlink() or not os.access(ROOT,os.W_OK):raise ValueError("Managed host store/generations is missing or not writable; set MAP_UID/MAP_GID to the owner")
    g=secrets.token_hex(8);folder=generation_path(g)
    with psycopg2.connect("") as conn:
        with conn.cursor() as cur:
            cur.execute("SELECT pg_try_advisory_lock(726592031)")
            if not cur.fetchone()[0]:raise RuntimeError("Another importer is active")
            old=read_state(cur)
            conn.commit()
            if old:
                old_path=generation_path(old["generation"])
                old_snapshot=snapshot_path(old_path)
                if sha256(old_snapshot)!=old["snapshot"]["sha256"]:raise RuntimeError("Stored managed snapshot digest mismatch")
                ensure_reader(cur,password);conn.commit()
                known_entry=next((v for v in old["inputs"] if v["sha256"]==source["sha256"]),None)
                known=known_entry is not None
                same_extent=known and known_entry["region_bbox"]==source["region_bbox"]
                if override is not None and known and old.get("bbox")==override:same_extent=True
                if same_extent and settings==old["settings"] and (mode=="append" or len(old["inputs"])==1) and (override is None or old.get("bbox")==override) and (override is not None or old.get("bbox_basis")!="explicit REGION_BBOX"):
                    publish_pointer(old["generation"])
                    print("SKIP: verified input already present; no rebuild",flush=True);return
            folder.mkdir(mode=0o755)
            active_committed=False;created=False
            try:
                inputs=(old["inputs"] if old and mode=="append" else [])
                if not any(x["sha256"]==source["sha256"] for x in inputs):inputs=inputs+[source]
                elif old and mode=="append" and not same_extent:
                    # Append never shrinks the coverage already selected.
                    extended=source.copy()
                    extended["region_bbox"]=union_bbox(known_entry["region_bbox"],source["region_bbox"])
                    extended["bbox_basis"]="union of selected extents of the same PBF"
                    inputs=[extended if x["sha256"]==source["sha256"] else x for x in inputs]
                if len(inputs)>128:raise ValueError("Too many snapshot inputs; start a new region")
                bbox=inputs[0]["region_bbox"]
                for inp in inputs[1:]:bbox=union_bbox(bbox,inp["region_bbox"])
                source_union=bbox
                # Explicit AOI selects the displayed/terrain area for the
                # merged snapshot without clipping a single vector object.
                if override is not None:bbox=override
                print("Planned active extent:",bbox,"Full snapshot selected input extent:",source_union,"DEM mode:",settings["dem_mode"],flush=True)
                effective_settings,dem_fallback=plan_terrain(bbox,settings,explicit=override is not None)
                if dem_fallback:
                    print("WARNING: automatic DEM unavailable for selected extent: "+dem_fallback+
                          ". Importing the complete vector snapshot without relief; no heights fabricated. "
                          "Set REGION_BBOX or use DEM_MODE=off. Re-run with selected DEM area to enable relief.",flush=True)
                if effective_settings["dem_mode"]=="auto":
                    cells=dem_tiles(bbox,effective_settings["max_tiles"])
                    print("Selected DEM cells:",[name for _,_,name in cells],flush=True)
                for kind in ("style","vector","raster"):(folder/kind).mkdir()
                staged=folder/"vector"/"source.osm.pbf"
                if old and mode=="append":
                    if known:shutil.copyfile(old_snapshot,staged);merge_stats=None
                    else:merge_stats=merge_snapshots(old_snapshot,SOURCE,staged)
                else:shutil.copyfile(SOURCE,staged);merge_stats=None
                snapshot=inspect_pbf(staged)
                if mode=="replace" or not old:
                    if snapshot["sha256"]!=source["sha256"]:raise RuntimeError("Input changed during staging")
                elif sha256(SOURCE)!=source["sha256"]:raise RuntimeError("Input changed during merge")
                terrain=prepare_dem(bbox,folder/"raster",effective_settings,manual)
                if dem_fallback:terrain.update(requested_mode=settings["dem_mode"],reason=dem_fallback)
                terrain["bbox"]=bbox
                for vector in (folder/"raster").glob("*.geojson"):
                    vector.rename(folder/"vector"/vector.name)
                configure_generation(g,folder,bbox,terrain)
                payload={"source_id":"regional","sha256":snapshot["sha256"],"pbf_bytes":snapshot["pbf_bytes"],
                         "replication_timestamp":snapshot["replication_timestamp"],"timestamp_basis":"PBF replication header",
                         "actual_node_bbox":snapshot["actual_node_bbox"],"selected_render_bbox":bbox,
                         "import_method":"osm2pgsql 2.1.1 Flex / PostGIS"}
                write_json(folder/"source.json",payload)
                (folder/"source.sha256").write_text(snapshot["sha256"]+"\n")
                # Schema names are generated internally. Preserve all old
                # active data through complete new importer and DEM success.
                cur.execute("INSERT INTO region_control.staged VALUES (%s)",(g,))
                for name in schemas(g):
                    cur.execute(sql.SQL("CREATE SCHEMA {}; REVOKE ALL ON SCHEMA {} FROM PUBLIC").format(sql.Identifier(name),sql.Identifier(name)))
                conn.commit();created=True
                flex=folder/"flex.lua";flex.write_text(replaced((HERE/"flex.lua").read_text(),g))
                version=subprocess.check_output(["osm2pgsql","--version"],stderr=subprocess.STDOUT,text=True)
                if not re.search(r"\b2\.1\.1\b",version):raise RuntimeError("Unexpected osm2pgsql version")
                subprocess.run(["osm2pgsql","--create","--slim","--middle-schema="+schemas(g)[1],
                    "--output=flex","--style="+str(flex),"--cache="+str(cache),"--number-processes="+str(threads),str(staged)],check=True,timeout=7200)
                cur.execute(replaced((HERE/"render.sql").read_text(),g))
                ensure_reader(cur,password)
                cur.execute(sql.SQL("GRANT USAGE ON SCHEMA {} TO region_reader; GRANT SELECT ON ALL TABLES IN SCHEMA {} TO region_reader").format(sql.Identifier(schemas(g)[3]),sql.Identifier(schemas(g)[3])))
                cur.execute(sql.SQL("SELECT (SELECT count(*) FROM {}.points)+(SELECT count(*) FROM {}.lines)+(SELECT count(*) FROM {}.areas)").format(*([sql.Identifier(schemas(g)[3])]*3)))
                if not cur.fetchone()[0]:raise RuntimeError("No renderable geometry after import")
                state={"generation":g,"inputs":inputs,"snapshot":snapshot,"bbox":bbox,"selected_input_union_bbox":source_union,"bbox_basis":"explicit REGION_BBOX" if override is not None else "union of input selected extents","settings":settings,"terrain":terrain,"merge":merge_stats,"inventory":inventory(cur,g)}
                write_json(folder/"manifest.json",state);flex.unlink()
                cur.execute("INSERT INTO region_control.active VALUES (true,%s,%s) ON CONFLICT(singleton) DO UPDATE SET magic=EXCLUDED.magic,manifest=EXCLUDED.manifest",(MAGIC,Json(state)))
                cur.execute("DELETE FROM region_control.staged WHERE generation=%s",(g,))
                conn.commit();active_committed=True
                publish_pointer(g)
                print("Ready generation",g,"bounds",bbox,"terrain",terrain.get("coverage_fraction"),flush=True)
                # Retire only old managed data. A stale renderer should be
                # stopped before importing; launcher does so.
                if old:cleanup_generation(conn,old["generation"],old["inventory"])
            except BaseException:
                conn.rollback()
                if not active_committed:
                    if created:
                        # Safe cleanup of this unique new generation, which
                        # had no prior user-owned contents. RESTRICT still
                        # refuses unexpected external dependencies.
                        with conn.cursor() as retry:failed=inventory(retry,g)
                        cleaned=cleanup_generation(conn,g,failed)
                        if cleaned:
                            with conn.cursor() as retry:retry.execute("DELETE FROM region_control.staged WHERE generation=%s",(g,))
                            conn.commit()
                    elif folder.is_dir():shutil.rmtree(folder)
                raise

if __name__=="__main__":
    try:main()
    except Exception as exc:
        print("Regional import failed:",type(exc).__name__,str(exc),file=sys.stderr)
        sys.exit(1)
