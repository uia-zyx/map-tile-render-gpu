"""One checked regional generation at a time; new PBFs use native Osmium.
Legacy Flex generations remain readable; never overwrite user-owned data.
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
import time
import tempfile
import psycopg2
import regional_data as regional
import osmium_thematic
import contour_store
from psycopg2 import sql
from psycopg2.extras import Json
from regional_data import *

ROOT=Path("/generations")
SOURCE=Path("/data/source.osm.pbf")
SCHEMA_BASES=("region_raw","region_middle","region_meta","map_region")
MAGIC="map-tile-render-regional-v1"

def settings_from_env():
    e=os.environ
    mode=e.get("IMPORT_MODE","auto")
    if mode not in ("auto","append","replace"):raise ValueError("IMPORT_MODE must be auto, append or replace")
    requested_profile=e.get("OSM_IMPORT_PROFILE","osmium")
    if requested_profile not in ("flex","osmium"):
        raise ValueError("New imports use Osmium; remove OSM_IMPORT_PROFILE or set osmium")
    if requested_profile=="flex" and mode!="auto":
        raise ValueError("New Flex imports are retired; remove OSM_IMPORT_PROFILE=flex or set osmium to explicitly rebuild with Osmium (existing generation preserved)")
    error_policy=e.get("OSM_OSMIUM_ERROR_POLICY","report")
    if error_policy not in ("fail","report"):raise ValueError("OSM_OSMIUM_ERROR_POLICY must be fail or report")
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
    return mode,p,{"render_mode":"direct","import_profile":"osmium","osmium_error_policy":error_policy,"dem_mode":dm,"copernicus_license":e.get("DEM_ACCEPT_COPERNICUS_LICENSE","0")=="1",
       "max_tiles":bounded_int(e.get("DEM_MAX_TILES","0"),"DEM_MAX_TILES",0,169),
       "download_max_bytes":bounded_int(e.get("DEM_DOWNLOAD_MAX_GIB","0"),"DEM_DOWNLOAD_MAX_GIB",0,1024)*GIB,
       "resolution_m":bounded_int(e.get("DEM_RESOLUTION_M","30"),"DEM_RESOLUTION_M",30,1000),
       "contour_interval_m":bounded_int(e.get("DEM_CONTOUR_INTERVAL_M","20"),"DEM_CONTOUR_INTERVAL_M",5,1000),
       "manual_attribution":attribution,"manual_sha256":sha256(p) if p else None}

def schemas(g):
    if not GENERATION.fullmatch(g):raise ValueError("Invalid generation")
    return [s+"_"+g for s in SCHEMA_BASES]

def generation_path(g):
    schemas(g)
    path=ROOT/g
    if path.is_symlink():raise RuntimeError("Managed generation directory may not be a symlink")
    return path

def snapshot_path(folder,max_bytes=PBF_MAX_BYTES):
    # Existing managed named-volume layout is readable after an explicit copy.
    # No automatic migration or fallback to a different generation.
    if not folder.is_dir():
        raise RuntimeError("Active generation missing from host store; migrate the previous named volume or use a fresh database and store")
    vector=folder/"vector"
    if vector.is_symlink():raise RuntimeError("Managed vector directory may not be a symlink")
    path=vector/"source.osm.pbf" if vector.is_dir() else folder/"source.osm.pbf"
    regular(path,max_bytes)
    return path

def publish_pointer(g):
    target=ROOT/"active"
    tmp=ROOT/(".active-"+secrets.token_hex(8))
    # The renderer consumes this single atomic, validated text pointer.
    with tmp.open("x") as f:f.write(g+"\n");f.flush();os.fsync(f.fileno())
    tmp.chmod(0o644);tmp.replace(target)

def configure_generation(g, folder, bbox, terrain, available=None):
    draft=json.loads((HERE/"config.json").read_text())
    w,s,e,n=bbox
    span=max(e-w,n-s)
    # Web Mercator display remains bounded even for polar/worldwide source extents.
    draft["view"]={"lon":(w+e)/2,"lat":max(-85.05112878,min(85.05112878,(s+n)/2)),"zoom":max(0,min(19,int(math.floor(math.log2(360/span)))) )}
    for table in draft["catalog"]["sources"][0]["tables"]:table["schema"]="map_region_"+g
    layers=[]
    contour_names=contour_store.names(terrain)
    contour_tables=[]
    # Relative paths are rooted at the generated style/config.json.
    # Only internally generated terrain and vector names are admitted here.
    for layer in draft["layers"]:
        path=layer.get("path","")
        if layer["id"] in contour_names:
            # The normal indexed, bbox-based PostGIS query path; do not load
            # even a compact whole-region vector file at renderer startup.
            artifact="vector/"+layer["id"]+".fgb"
            if not (folder/artifact).is_file() and (available is None or artifact not in available):continue
            table=contour_names[layer["id"]]
            contour_tables.append({"id":layer["id"],"schema":schemas(g)[2],"table":table,"geometry_column":"way"})
            layer["kind"]="postgis";layer.pop("path",None)
        elif path.startswith("data/"):
            name=Path(path).name
            kind="raster" if name.endswith(".tif") else "vector"
            if not (folder/kind/name).is_file() and (available is None or f"{kind}/{name}" not in available):continue
            layer["path"]="../"+kind+"/"+name
        elif path=="paper-background.geojson":
            layer["path"]="../vector/paper-background.geojson"
        if layer["id"]=="contours":layer["title"]+=f" · {terrain['contour_interval_m']} м"
        if layer["id"]=="index-contours":layer["title"]+=f" · {terrain['contour_interval_m']*5} м"
        layers.append(layer)
    if contour_tables:
        draft["catalog"]["sources"].append({"id":"regional-terrain","title":"Горизонтали рельефа региона","dsn_env":"MAP_REGION_DSN","tables":contour_tables})
        draft["catalog"]["trees"].extend({"source_id":"regional-terrain","table_id":t["id"],
                                          "nodes":[{"kind":"layer","layer_id":t["id"]}]} for t in contour_tables)
    draft["layers"]=layers
    if terrain["mode"]=="auto":
        coverage=terrain.get("source_resolution_summary",{})
        count90=coverage.get("glo90_tiles",0)
        if not count90 or coverage.get("glo30_tiles",0):draft["attribution"]+="; "+COPERNICUS_NOTICE
        if count90:draft["attribution"]+="; "+COPERNICUS_GLO90_NOTICE
    elif terrain["mode"]=="manual":draft["attribution"]+="; "+terrain["sources"][0]["attribution"]
    elif terrain.get("requested_mode")=="auto":draft["attribution"]+="; Рельеф отключен автоматически (ограничения области или согласия; см. manifest.json и лог импорта)"
    write_json(folder/"style"/"config.json",draft)
    if terrain.get("native_terrain") is not None:
        if terrain["mode"]!="auto" or terrain["native_terrain"].get("path")!="raster/dem-native.tif":raise RuntimeError("Invalid managed native DEM provenance")
        coverage=terrain.get("source_resolution_summary",{})
        native_title=("Copernicus GLO-30/GLO-90 · исходная DSM (90 м в пропусках)" if coverage.get("glo30_tiles",0) else "Copernicus GLO-90 · исходная DSM (90 м)") if coverage.get("glo90_tiles",0) else "Copernicus GLO-30 · исходная DSM"
        registry=[{"id":"regional-dem","title":native_title, "path":"raster/dem-native.tif","target_epsg":terrain["target_epsg"],"units":"metres","surface_kind":"dsm","allow_approximate_grounding":terrain["native_terrain"].get("allow_approximate_grounding") is True,"vertical_datum":"EGM2008"}]
    else:
        registry=[{"id":"regional-dem","title":"Рельеф региона","path":"raster/dem.tif","target_epsg":terrain["target_epsg"]}] if terrain["mode"]!="off" else []
    write_json(folder/"dem-registry.json",registry)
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
            if any(k not in ("r","p","i","I","S","t") for a,b,k in relations):
                conn.rollback();return False
            # A partitioned root auto-drops its own attached children even
            # with RESTRICT, so first refuse inheritance across managed
            # schema boundaries. Do not remove any external partition.
            cur.execute("""SELECT cn.nspname,cc.relname,pn.nspname,pc.relname
              FROM pg_inherits i JOIN pg_class cc ON cc.oid=i.inhrelid
              JOIN pg_namespace cn ON cn.oid=cc.relnamespace
              JOIN pg_class pc ON pc.oid=i.inhparent
              JOIN pg_namespace pn ON pn.oid=pc.relnamespace
              WHERE cn.nspname=ANY(%s) OR pn.nspname=ANY(%s)""",(schemas(g),schemas(g)))
            edges=cur.fetchall();managed=set(schemas(g))
            if any(cn not in managed or pn not in managed for cn,_,pn,_ in edges):
                conn.rollback();return False
            children={(cn,c) for cn,c,pn,p in edges}
            tables=[sql.SQL("{}.{}").format(sql.Identifier(a),sql.Identifier(b)) for a,b,k in relations if k in ("r","p") and (a,b) not in children]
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

# Only files generated by this importer are eligible for reconciliation.
# The manifest itself and physical PostGIS schema are never reconstructed.
def artifact_paths(terrain):
    paths={"style/config.json":16*1024**2,"dem-registry.json":16*1024**2,
           "vector/paper-background.geojson":VECTOR_MAX_BYTES,"source.json":16*1024**2,"source.sha256":1024}
    mode=terrain["mode"]
    if mode not in ("off","auto","manual"):raise RuntimeError("Unknown managed terrain mode")
    if mode!="off":
        paths.update({"raster/dem.tif":DEM_TOTAL_MAX_BYTES,"raster/relief.tif":DEM_TOTAL_MAX_BYTES,
                      "vector/heights.geojson":VECTOR_MAX_BYTES})
        if terrain.get("native_terrain") is not None:
            if mode!="auto" or terrain["native_terrain"].get("path")!="raster/dem-native.tif":raise RuntimeError("Invalid managed native DEM provenance")
            paths["raster/dem-native.tif"]=DEM_NATIVE_MAX_BYTES
        for name,count in terrain["contour_counts"].items():
            if name not in ("contours","index-contours") or type(count) is not int or count<=0:
                raise RuntimeError("Invalid managed contour inventory")
            suffix=contour_file_suffix(terrain.get("contour_storage",LEGACY_CONTOUR_STORAGE))
            paths["vector/"+name+suffix]=CONTOUR_FILE_MAX_BYTES if suffix==".fgb" else VECTOR_MAX_BYTES
    return paths

def artifact_records(folder,terrain,deadline):
    return {name:{"bytes":regular(folder/name,limit),"sha256":sha256(folder/name,deadline)}
            for name,limit in artifact_paths(terrain).items()}

def source_payload(snapshot,bbox,profile="flex"):
    return {"source_id":"regional","sha256":snapshot["sha256"],"pbf_bytes":snapshot["pbf_bytes"],
            "replication_timestamp":snapshot["replication_timestamp"],"timestamp_basis":"PBF replication header",
            "actual_node_bbox":snapshot["actual_node_bbox"],"selected_render_bbox":bbox,
            "import_method":"Osmium Tool 1.18.0 / PostGIS (thematic physical partitions)" if profile=="osmium" else "osm2pgsql 2.1.1 Flex / PostGIS (direct three tables)"}

def verified_auto_state(cur,state,folder,allow_legacy_layout=False):
    # A missing/damaged disk manifest, unexpected relation, or symlink is an
    # interrupted/modified generation. Never infer provenance from remaining files.
    if not folder.is_dir() or folder.is_symlink():raise RuntimeError("AUTO: active generation folder missing; preserve database and inspect store")
    manifest=folder/"manifest.json"
    try:
        regular(manifest,16*1024**2)
        disk=json.loads(manifest.read_text())
    except (OSError,ValueError) as exc:raise RuntimeError("AUTO: missing or invalid active manifest; preserve database and inspect store") from exc
    if disk!=state:raise RuntimeError("AUTO: disk and database manifests differ; preserve generation")
    if inventory(cur,state["generation"])!=state["inventory"]:
        raise RuntimeError("AUTO: managed SQL inventory differs; preserve generation; inspect database")
    if state.get("settings",{}).get("import_profile")=="osmium":
        osmium_thematic.validate_inventory(cur,schemas(state["generation"])[3],state["inventory"],contour_store.expected_relations(schemas(state["generation"])[2],state["terrain"]))
    if not allow_legacy_layout and not (folder/"style").is_dir() and (folder/"config.json").exists():
        raise RuntimeError("AUTO: legacy generation layout requires explicit migration; preserve files")
    for kind in ("style","vector","raster"):
        directory=folder/kind
        if directory.is_symlink() or (directory.exists() and not directory.is_dir()):
            raise RuntimeError("AUTO: invalid managed directory; preserve generation")

def auto_snapshot_path(folder,source,state,max_pbf,deadline):
    # A lost snapshot is repairable only if the submitted PBF is the exact
    # committed full snapshot, not merely one input of a merged region.
    vector=folder/"vector"
    path=vector/"source.osm.pbf" if vector.is_dir() or not (folder/"source.osm.pbf").exists() else folder/"source.osm.pbf"
    if path.is_symlink():raise RuntimeError("AUTO: managed snapshot symlink")
    if not path.exists():
        if source["sha256"]!=state["snapshot"]["sha256"] or source["pbf_bytes"]!=state["snapshot"]["pbf_bytes"]:
            raise RuntimeError("AUTO: stored snapshot missing; submitted PBF is not the committed full snapshot; preserve generation")
        return SOURCE,path
    if regular(path,max_pbf)!=state["snapshot"]["pbf_bytes"] or sha256(path,deadline)!=state["snapshot"]["sha256"]:
        raise RuntimeError("Stored managed snapshot digest mismatch; preserve generation")
    return path,None

def validate_artifact(path,name,limit,ledger,deadline):
    size=regular(path,limit)
    if ledger is not None:
        record=ledger[name]
        if size!=record["bytes"] or sha256(path,deadline)!=record["sha256"]:
            raise RuntimeError("AUTO: managed artifact differs from manifest: "+name+"; preserve existing file")

def auto_reconcile(folder,state,settings,manual,snapshot_missing,max_pbf,reserve,deadline):
    terrain=state["terrain"];expected=artifact_paths(terrain);ledger=state.get("artifacts")
    if terrain.get("contour_storage") == CONTOUR_STORAGE and ledger is None:
        raise RuntimeError("AUTO: indexed contour generation requires its artifact ledger")
    if ledger is not None:
        if not isinstance(ledger,dict) or set(ledger)!=set(expected) or any(
            not isinstance(v,dict) or type(v.get("bytes")) is not int or v["bytes"]<=0 or
            not isinstance(v.get("sha256"),str) or not HEX.fullmatch(v["sha256"]) for v in ledger.values()):
            raise RuntimeError("AUTO: invalid managed artifact ledger; preserve manifest")
    missing=[]
    for name,limit in expected.items():
        path=folder/name
        if path.is_symlink():raise RuntimeError("AUTO: managed artifact symlink: "+name)
        if path.exists():validate_artifact(path,name,limit,ledger,deadline)
        else:missing.append(name)
    # Legacy manifests have no file digests. Verify their renderer provenance
    # and schema explicitly, and never overwrite a present derived file.
    if ledger is None:
        if "source.sha256" not in missing and (folder/"source.sha256").read_text().strip()!=state["snapshot"]["sha256"]:
            raise RuntimeError("AUTO: legacy source digest mismatch")
        if "source.json" not in missing:
            payload=json.loads((folder/"source.json").read_text())
            if not isinstance(payload,dict) or any(payload.get(k)!=v for k,v in source_payload(state["snapshot"],state["bbox"],state.get("settings",{}).get("import_profile","flex")).items()):
                raise RuntimeError("AUTO: legacy source provenance mismatch")
        if "style/config.json" not in missing:
            config=json.loads((folder/"style/config.json").read_text())
            tables=config["catalog"]["sources"][0]["tables"]
            if not isinstance(config.get("layers"),list) or not config["layers"] or {table["table"] for table in tables}!={"planet_osm_polygon","planet_osm_line","planet_osm_point"} or any(
                table["schema"]!=schemas(state["generation"])[3] for table in tables):
                raise RuntimeError("AUTO: legacy style schema mismatch")
        if "dem-registry.json" not in missing:
            registry=json.loads((folder/"dem-registry.json").read_text())
            if registry!=([{"id":"regional-dem","title":"Рельеф региона","path":"raster/dem.tif","target_epsg":terrain["target_epsg"]}] if terrain["mode"]!="off" else []):
                raise RuntimeError("AUTO: legacy DEM registry mismatch")
        if terrain["mode"]!="off":
            dem=None
            if "raster/dem.tif" not in missing:
                dem=regional._physical_dem(folder/"raster/dem.tif",DEM_TOTAL_MAX_BYTES)
                gt=dem.GetGeoTransform()
                if dem.GetSpatialRef().GetAuthorityCode(None)!=str(terrain["target_epsg"]) or abs(abs(gt[1])-terrain["resolution_m"])>1e-6 or abs(abs(gt[5])-terrain["resolution_m"])>1e-6:
                    raise RuntimeError("AUTO: legacy DEM projection or resolution mismatch")
            if "raster/relief.tif" not in missing:
                gdal,_=regional._gdal()
                relief=gdal.Open(str(folder/"raster/relief.tif"))
                if relief is None or relief.RasterCount<3 or (dem is not None and (relief.RasterXSize,relief.RasterYSize)!=(dem.RasterXSize,dem.RasterYSize)):
                    raise RuntimeError("AUTO: legacy relief file invalid")
                relief=None
            dem=None
            counts={f"vector/{name}.geojson":count for name,count in terrain["contour_counts"].items()}
            counts["vector/heights.geojson"]=terrain["height_samples"]
            for name,count in counts.items():
                if name not in missing:
                    doc=json.loads((folder/name).read_text())
                    if doc.get("type")!="FeatureCollection" or not isinstance(doc.get("features"),list) or len(doc["features"])!=count:
                        raise RuntimeError("AUTO: legacy terrain feature count mismatch: "+name)
    if not missing and snapshot_missing is None:
        print("AUTO: all managed artifacts present; no terrain/config regeneration",flush=True);return
    print("AUTO: missing artifacts:",", ".join(missing+(["vector/source.osm.pbf"] if snapshot_missing is not None else [])),flush=True)
    # Generate and verify all missing products in a private directory on the
    # same store. Linking an already verified regular file is atomic and never
    # replaces an existing path; interruption can only leave verified products.
    with tempfile.TemporaryDirectory(prefix=".repair-",dir=ROOT) as temp:
        stage=Path(temp)
        for kind in ("style","vector","raster"):(stage/kind).mkdir()
        if snapshot_missing is not None:
            require_store_space(ROOT,state["snapshot"]["pbf_bytes"],reserve)
            copy_snapshot(SOURCE,stage/"vector"/"source.osm.pbf",deadline,max_pbf)
            if sha256(stage/"vector"/"source.osm.pbf",deadline)!=state["snapshot"]["sha256"]:
                raise RuntimeError("AUTO: input changed during snapshot repair")
        contour_storage=terrain.get("contour_storage",LEGACY_CONTOUR_STORAGE)
        suffix=contour_file_suffix(contour_storage)
        contour_files={f"vector/{name}{suffix}" for name in terrain.get("contour_counts",{})}
        terrain_missing=[name for name in missing if name.startswith("raster/") or name in contour_files or name=="vector/heights.geojson"]
        if terrain_missing:
            if "raster/dem.tif" in terrain_missing or "raster/dem-native.tif" in terrain_missing:
                # A missing canonical DEM must be recreated from the original
                # documented physical input; source checksums/terrain metadata
                # must reproduce the active manifest before touching the store.
                actual=prepare_dem(state["bbox"],stage/"raster",settings,manual,deadline=deadline,cache_dir=ROOT/".dem-cache",reserve=reserve,make_native=terrain.get("native_terrain") is not None,contour_storage=contour_storage)
                actual["bbox"]=state["bbox"]
                if actual!=terrain:raise RuntimeError("AUTO: regenerated DEM differs from active terrain provenance; use explicit import")
                for pattern in ("*.geojson","*.fgb"):
                    for vector in (stage/"raster").glob(pattern):vector.rename(stage/"vector"/vector.name)
            else:
                dem=folder/"raster"/"dem.tif"
                regional._physical_dem(dem,DEM_TOTAL_MAX_BYTES)
                if "raster/relief.tif" in terrain_missing:
                    subprocess.run(["gdaldem","color-relief",str(dem),str(HERE/"relief-colors.txt"),str(stage/"raster"/"relief.tif"),
                       "-alpha","-q","-co","TILED=YES","-co","COMPRESS=DEFLATE"],check=True,timeout=remaining(deadline,300))
                if contour_files.intersection(terrain_missing):
                    counts=contours_from_dem(dem,stage/"vector",terrain["contour_interval_m"],contour_storage,deadline,reserve)
                    if counts!=terrain["contour_counts"]:raise RuntimeError("AUTO: contour regeneration differs from active terrain")
                if "vector/heights.geojson" in terrain_missing:
                    count=sampled_heights(dem,stage/"vector"/"heights.geojson",state["bbox"])
                    if count!=terrain["height_samples"]:raise RuntimeError("AUTO: height regeneration differs from active terrain")
        if any(name in missing for name in ("style/config.json","dem-registry.json","vector/paper-background.geojson")):
            configure_generation(state["generation"],stage,state["bbox"],terrain,available=set(expected))
        if "source.json" in missing:write_json(stage/"source.json",source_payload(state["snapshot"],state["bbox"],state.get("settings",{}).get("import_profile","flex")))
        if "source.sha256" in missing:(stage/"source.sha256").write_text(state["snapshot"]["sha256"]+"\n")
        for name in missing:validate_artifact(stage/name,name,expected[name],ledger,deadline)
        for name in missing:
            with (stage/name).open("rb") as file:os.fsync(file.fileno())
        if snapshot_missing is not None:
            with (stage/"vector"/"source.osm.pbf").open("rb") as file:os.fsync(file.fileno())
        for name in missing:
            target=folder/name;target.parent.mkdir(exist_ok=True)
            os.link(stage/name,target,follow_symlinks=False)
        if snapshot_missing is not None:
            snapshot_missing.parent.mkdir(exist_ok=True)
            os.link(stage/"vector"/"source.osm.pbf",snapshot_missing,follow_symlinks=False)
        print("AUTO: repaired only missing managed files; no PostGIS reimport",flush=True)

def ensure_reader(cur,password):
    cur.execute("SELECT rolname,rolsuper,rolcreaterole,rolcreatedb,rolreplication FROM pg_roles WHERE rolname='region_reader'")
    role=cur.fetchone()
    if role:
        if any(role[1:]):raise RuntimeError("Unexpected privileged renderer reader")
        # Existing reader belongs to the dedicated example; do not silently
        # rotate credentials. Verify the submitted password separately.
        with psycopg2.connect(user="region_reader",password=password,connect_timeout=15) as test:
            with test.cursor() as probe:probe.execute("SELECT 1")
    else:
        cur.execute(sql.SQL("CREATE ROLE region_reader LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION PASSWORD {}").format(sql.Literal(password)))
        cur.execute("ALTER ROLE region_reader SET default_transaction_read_only TO on")

def ensure_auto_reader(cur,g,password,profile="flex",terrain=None):
    # Restore only absent access to the three managed physical relations.
    # Existing role/password validation and least-privilege checks are retained.
    ensure_reader(cur,password)
    schema=schemas(g)[3]
    cur.execute("SELECT has_schema_privilege('region_reader',%s,'USAGE')",(schema,))
    if not cur.fetchone()[0]:
        cur.execute(sql.SQL("GRANT USAGE ON SCHEMA {} TO region_reader").format(sql.Identifier(schema)))
        print("AUTO: restored managed reader schema access",flush=True)
    names=("planet_osm_point","planet_osm_line","planet_osm_polygon")
    if profile=="osmium":
        roots,leaves=osmium_thematic.expected_tables()
        names=sorted(roots|(leaves-{osmium_thematic.QUARANTINE}))
    for name in names:
        cur.execute("SELECT has_table_privilege('region_reader',%s,'SELECT')",(schema+"."+name,))
        if not cur.fetchone()[0]:
            cur.execute(sql.SQL("GRANT SELECT ON {}.{} TO region_reader").format(sql.Identifier(schema),sql.Identifier(name)))
            print("AUTO: restored managed reader access",name,flush=True)
    if terrain is not None:contour_store.grant_reader(cur,schemas(g)[2],terrain)

def analyze_active_generation(conn,g,deadline,target,missing_only=False):
    """Refresh planner statistics, not indexes or data. After successful cutover,
    while still holding import's session advisory lock. Timeout/failure is visible
    but cannot invalidate already-published data; manual maintenance can retry."""
    schema=schemas(g)[3]
    for table in ("planet_osm_point","planet_osm_line","planet_osm_polygon"):
        seconds=min(900,deadline-time.monotonic())
        if seconds<=0:
            print("Post-import ANALYZE deferred: job time budget exhausted; use postgis-maintenance.sh analyze",flush=True)
            return
        started=time.monotonic()
        try:
            with conn.cursor() as cur:
                if missing_only:
                    # Refresh a missing or stale estimate without touching data
                    # or indexes; do not make a whole region re-import.
                    # Match the configured server autovacuum threshold, keeping
                    # small-table churn from forcing repeated samples.
                    cur.execute("""SELECT (s.last_analyze IS NOT NULL OR s.last_autoanalyze IS NOT NULL)
                        AND c.reltuples >= 0
                        AND s.n_mod_since_analyze < greatest(50,
                        current_setting('autovacuum_analyze_threshold')::int
                        + c.reltuples * current_setting('autovacuum_analyze_scale_factor')::float)
                        FROM pg_stat_all_tables s JOIN pg_class c ON c.oid=s.relid
                        WHERE s.schemaname=%s AND s.relname=%s""",(schema,table))
                    row=cur.fetchone()
                    if row and row[0]:
                        print("AUTO: ANALYZE still current",table,flush=True);conn.commit();continue
                cur.execute("SELECT set_config('statement_timeout',%s,true), set_config('lock_timeout','2s',true), set_config('default_statistics_target',%s,true)",(str(max(1,int(seconds*1000))),str(target)))
                cur.execute(sql.SQL("ANALYZE {}.{}").format(sql.Identifier(schema),sql.Identifier(table)))
            conn.commit()
            print("Post-import ANALYZE",table,"seconds",round(time.monotonic()-started,3),flush=True)
        except psycopg2.Error as exc:
            conn.rollback()
            print("Post-import ANALYZE deferred",table,exc.pgcode or type(exc).__name__,"; use postgis-maintenance.sh analyze",flush=True)

def main():
    requested_mode,manual,settings=settings_from_env()
    profile="osmium"
    legacy_profile_requested=os.environ.get("OSM_IMPORT_PROFILE","osmium")=="flex"
    automatic=requested_mode=='auto'
    expected_generation=os.environ.get('RMS_BOOTSTRAP_EXPECTED_GENERATION','')
    if expected_generation and (not automatic or not re.fullmatch(r'[a-f0-9]{16}',expected_generation)):
        raise ValueError('Invalid Compose region selection guard')
    dem_recovery=os.environ.get("RMS_BOOTSTRAP_DEM_RECOVERY")=="1"
    if dem_recovery and not expected_generation:raise ValueError("DEM recovery requires the validated generation guard")
    mode=('replace' if expected_generation else 'append') if automatic else requested_mode
    analyze_target=bounded_int(os.environ.get("REGION_PG_ANALYZE_STATISTICS_TARGET","250"),"REGION_PG_ANALYZE_STATISTICS_TARGET",100,1000)
    phase_start=time.monotonic();timings={}
    def phase(name):
        nonlocal phase_start
        now=time.monotonic();timings[name]=round(now-phase_start,3);phase_start=now
        print("Import stage "+name+": "+str(timings[name])+"s",flush=True)
    password=os.environ["MAP_READER_PASSWORD"]
    if not re.fullmatch(r"[A-Za-z0-9_-]{20,128}",password):raise ValueError("Use a random 20-128 character reader password (letters, digits, _ or -)")
    cache_raw=os.environ.get("OSM_CACHE_MB","auto")
    threads_raw=os.environ.get("OSM_THREADS","auto")
    if "auto" in (cache_raw,threads_raw):
        cache_auto,threads_auto,memory,cpu=subprocess.check_output(
            ["/bin/sh",str(Path(__file__).with_name("resource-profile.sh")),"import"],
            text=True,timeout=10).split()
        print(f"Importer resource profile: effective_memory_mib={memory} effective_cpu_count={cpu}",flush=True)
        if cache_raw=="auto":cache_raw=cache_auto
        if threads_raw=="auto":threads_raw=threads_auto
    cache=bounded_int(cache_raw,"OSM_CACHE_MB",0,65536)
    threads=bounded_int(threads_raw,"OSM_THREADS",1,64)
    # libosmium uses this bounded worker pool for PBF I/O and decompression.
    os.environ["OSMIUM_POOL_THREADS"]=str(threads)
    print(f"Importer resources: OSM_CACHE_MB={cache} OSM_THREADS={threads}",flush=True)
    max_pbf=bounded_int(os.environ.get("OSM_MAX_PBF_GIB","2"),"OSM_MAX_PBF_GIB",1,MAX_PBF_GIB)*GIB
    job_seconds=bounded_int(os.environ.get("OSM_JOB_TIMEOUT_SECS",str(DEFAULT_JOB_SECS)),"OSM_JOB_TIMEOUT_SECS",60,MAX_JOB_SECS)
    inspect_seconds=bounded_int(os.environ.get("OSM_INSPECT_TIMEOUT_SECS","900"),"OSM_INSPECT_TIMEOUT_SECS",60,MAX_JOB_SECS)
    deadline=time.monotonic()+job_seconds
    node_mode=os.environ.get("OSM_NODE_STORE","auto")
    if node_mode not in ("auto","postgres","flat"):raise ValueError("OSM_NODE_STORE must be auto, postgres or flat")
    if node_mode=="postgres" and not automatic:raise ValueError("New Osmium imports use OSM_NODE_STORE=auto or flat; remove the retired postgres middle-table setting")
    max_flat=bounded_int(os.environ.get("OSM_MAX_FLAT_NODES_GIB","256"),"OSM_MAX_FLAT_NODES_GIB",1,1024)*GIB
    reserve=bounded_int(os.environ.get("OSM_STORE_RESERVE_GIB","1"),"OSM_STORE_RESERVE_GIB",1,1024)*GIB
    pg_floor=bounded_int(os.environ.get("OSM_PG_MIN_FREE_GIB","4"),"OSM_PG_MIN_FREE_GIB",1,16384)
    pg_factor=bounded_int(os.environ.get("OSM_PG_SPACE_FACTOR","32"),"OSM_PG_SPACE_FACTOR",8,128)
    pg_available=None
    measured=os.environ.get("MAP_PG_FREE_BYTES","")
    if measured:
        if not re.fullmatch(r"[0-9]{1,18}",measured):raise ValueError("Invalid launcher PostgreSQL disk measurement")
        pg_available=int(measured)
    # For AUTO, first hash the input. If its already-verified metadata is in
    # a matching committed manifest, no second osmium scan is necessary.
    expected_sha=os.environ.get("OSM_SHA256","")
    input_fingerprint=None
    def fingerprint():
        st=SOURCE.stat(follow_symlinks=False)
        return (st.st_size,st.st_mtime_ns,st.st_ino)
    if not automatic:
        if (max_pbf>PBF_MAX_BYTES or node_mode=="flat") and pg_available is None:
            raise ValueError("Large/flat-node import requires launcher PostgreSQL free-space preflight; run tools/start_renderer.py --example")
        source=inspect_pbf(SOURCE,expected_sha,max_pbf,deadline,inspect_seconds)
    else:
        size=regular(SOURCE,max_pbf);input_fingerprint=fingerprint()
        digest=sha256(SOURCE,deadline)
        if input_fingerprint!=fingerprint():raise RuntimeError("AUTO: input changed during SHA256 check")
        if expected_sha and (not HEX.fullmatch(expected_sha.lower()) or digest!=expected_sha.lower()):raise ValueError("PBF SHA256 mismatch; nothing imported")
        source=None
    requested_bbox=os.environ.get("REGION_BBOX","").strip()
    override=None
    if requested_bbox:
        try: override=checked_bbox([float(x) for x in requested_bbox.split(",")])
        except (ValueError,TypeError) as exc:raise ValueError("REGION_BBOX must be west,south,east,north in WGS84") from exc
    if not ROOT.is_dir() or ROOT.is_symlink() or not os.access(ROOT,os.W_OK):raise ValueError("Managed host store/generations is missing or not writable; set MAP_UID/MAP_GID to the owner")
    g=secrets.token_hex(8);folder=generation_path(g)
    with psycopg2.connect("",connect_timeout=15) as conn:
        with conn.cursor() as cur:
            cur.execute("SELECT pg_try_advisory_lock(726592031)")
            if not cur.fetchone()[0]:raise RuntimeError("Another importer is active")
            if legacy_profile_requested or node_mode=="postgres":
                cur.execute("SELECT to_regclass('region_control.active')")
                if not cur.fetchone()[0]:
                    raise ValueError("New imports use Osmium; remove OSM_IMPORT_PROFILE=flex and OSM_NODE_STORE=postgres (use auto)")
            old=read_state(cur)
            # One-shot Compose startup authorizes only the first import. A
            # concurrent cutover after its initial empty-store check must
            # never turn the startup request into an automatic append.
            if os.environ.get("RMS_BOOTSTRAP_FIRST_ONLY")=="1" and old is not None:
                raise RuntimeError("A generation became active during startup; retry startup without reimport")
            if expected_generation and (old is None or old["generation"]!=expected_generation):
                raise RuntimeError("Active region changed during selection; retry startup")
            print("New generation import profile:",profile,flush=True)
            if not automatic:conn.commit()
            if automatic:
                if old:verified_auto_state(cur,old,generation_path(old["generation"]),allow_legacy_layout=bool(expected_generation))
                recorded=next((v for v in old["inputs"] if v["sha256"]==digest and v["pbf_bytes"]==size),None) if old else None
                if recorded is not None and (override is not None or recorded["bbox_basis"] in ("PBF header region (actual node extent verified)","osmium actual node extent (header absent)")):
                    source=dict(recorded);source["expected_sha256_verified"]=bool(expected_sha)
                    print("AUTO: verified input SHA256; reused committed PBF metadata, no osmium rescan",flush=True)
                else:
                    source=inspect_pbf(SOURCE,expected_sha,max_pbf,deadline,inspect_seconds)
                    if source["sha256"]!=digest:raise RuntimeError("AUTO: input changed during inspection")
            phase("inspect_source")
            if override is not None:
                actual=source["actual_node_bbox"]
                if not (actual[0]<=override[0]<override[2]<=actual[2] and actual[1]<=override[1]<override[3]<=actual[3]):
                    raise ValueError("REGION_BBOX must be inside actual PBF node extent")
                source["region_bbox"]=override
                source["bbox_basis"]="operator override within verified actual node extent"
            print("Checked PBF:",json.dumps({"sha256":source["sha256"],"bytes":source["pbf_bytes"],"actual_node_bbox":source["actual_node_bbox"],"selected_bbox":source["region_bbox"],"bbox_basis":source["bbox_basis"],"mode":requested_mode},ensure_ascii=False),flush=True)
            if automatic:conn.commit()
            if old:
                old_path=generation_path(old["generation"])
                snapshot_missing=None
                if expected_generation:old_snapshot=None # replacement uses only the newly selected source
                elif automatic:old_snapshot,snapshot_missing=auto_snapshot_path(old_path,source,old,max_pbf,deadline)
                else:
                    old_snapshot=snapshot_path(old_path,max_pbf)
                    if sha256(old_snapshot,deadline)!=old["snapshot"]["sha256"]:raise RuntimeError("Stored managed snapshot digest mismatch")
                if not automatic:ensure_reader(cur,password);conn.commit()
                known_entry=next((v for v in old["inputs"] if v["sha256"]==source["sha256"]),None)
                known=known_entry is not None
                same_extent=known and known_entry["region_bbox"]==source["region_bbox"]
                if override is not None and known and old.get("bbox")==override:same_extent=True
                old_profile=old.get("settings",{}).get("import_profile","flex")
                # AUTO may continue serving a verified legacy generation. It
                # does not compare the new Osmium-only recipe against that
                # old parser or silently rebuild the same snapshot.
                old_selected_store=(osmium_thematic.node_index_plan(old["snapshot"],0 if node_mode=="flat" else cache,max_flat)[0]
                                    if old_profile=="osmium" and not automatic else None)
                retry_old_licence=retry_previous_dem_licence(old.get("terrain",{}),old["bbox"],settings)
                retry_old_terrain=retry_old_licence or retry_previous_tile_cap(old.get("terrain",{}),old["bbox"],settings)
                if dem_recovery and (not retry_old_terrain or len(old["inputs"])!=1 or not same_extent or source["sha256"]!=old["snapshot"]["sha256"] or source["region_bbox"]!=old["bbox"]):
                    raise RuntimeError("Stale or changed DEM recovery selection; previous generation preserved")
                # This one operator-approved setting change may keep a valid
                # vector-only generation running until an explicit import.
                reuse_exceptions={"render_mode","max_tiles","download_max_bytes"}
                if retry_old_licence:reuse_exceptions.add("copernicus_license")
                same_settings=all(settings.get(k)==old["settings"].get(k,"flex" if k=="import_profile" else None) for k in settings if k not in reuse_exceptions)
                same_reuse_settings=same_settings if old_profile=="osmium" else all(
                    settings.get(k)==old["settings"].get(k)
                    for k in settings if k not in reuse_exceptions|{"import_profile","osmium_error_policy"})
                same_bbox=(override is None or old.get("bbox")==override) and (override is not None or old.get("bbox_basis")!="explicit REGION_BBOX")
                if automatic and not expected_generation and old.get("render_mode")=="direct" and same_extent and same_reuse_settings and same_bbox:
                    if input_fingerprint!=fingerprint():raise RuntimeError("AUTO: input changed before reconciliation")
                    auto_reconcile(old_path,old,settings,manual,snapshot_missing,max_pbf,reserve,deadline)
                    ensure_auto_reader(cur,old["generation"],password,old_profile,old["terrain"]);conn.commit()
                    publish_pointer(old["generation"])
                    analyze_active_generation(conn,old["generation"],deadline,analyze_target,missing_only=True)
                    if old_profile=="flex" or legacy_profile_requested or node_mode=="postgres":
                        print("Legacy settings/generation retained without reimport; new imports require Osmium (remove OSM_IMPORT_PROFILE=flex / OSM_NODE_STORE=postgres)",flush=True)
                    if retry_old_terrain:
                        print("Existing validated vector generation retained without relief from former automatic "
                              + ("licence skip. " if retry_old_licence else "tile cap. ") +
                              "Run explicit IMPORT_MODE=replace (single source) or append (all prior snapshots retained) "
                              "to stage complete native DEM coverage; active generation remains safe.",flush=True)
                    print("AUTO SKIP: verified input and complete stages; no OSM import, no geometry copy",flush=True)
                    return
                if legacy_profile_requested or node_mode=="postgres":
                    raise ValueError("New imports use Osmium; remove OSM_IMPORT_PROFILE=flex and OSM_NODE_STORE=postgres (use auto). Existing generation preserved")
                if automatic and not expected_generation and known:
                    raise RuntimeError("AUTO: this PBF is already present but coverage/terrain settings or managed format changed; no geometry reimport performed. Use explicit IMPORT_MODE=append/replace to rebuild; active generation preserved")
                if automatic:ensure_reader(cur,password);conn.commit()
                if not automatic and not retry_old_terrain and same_extent and same_settings and (mode=="append" or old.get("render_mode")=="direct") and (mode=="append" or len(old["inputs"])==1) and same_bbox and old.get("resources",{}).get("node_store","postgres")==old_selected_store:
                    publish_pointer(old["generation"])
                    print("SKIP: verified input already present; no rebuild",flush=True)
                    if old.get("render_mode")!="direct":print("Existing generation retained. Use IMPORT_MODE=replace to explicitly rebuild with Osmium thematic tables.",flush=True)
                    return
            if legacy_profile_requested or node_mode=="postgres":
                raise ValueError("New imports use Osmium; remove OSM_IMPORT_PROFILE=flex and OSM_NODE_STORE=postgres (use auto). Existing data preserved")
            if (max_pbf>PBF_MAX_BYTES or node_mode=="flat") and pg_available is None:
                raise ValueError("Large/flat-node import requires launcher PostgreSQL free-space preflight; run tools/start_renderer.py --example")
            if expected_generation:print("AUTO: selected region replacement; prior generation preserved",flush=True)
            elif automatic:print("AUTO: new input; safe append staging, prior generation preserved",flush=True)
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
                if dem_recovery and effective_settings["dem_mode"]!="auto":raise RuntimeError("DEM recovery must stage real automatic terrain; prior generation preserved")
                if effective_settings["dem_mode"]=="auto":
                    cells=dem_tiles(bbox,effective_settings["max_tiles"])
                    print("Selected DEM cells:",[name for _,_,name in cells],flush=True)
                # Staging is additive until activation; keep the prior PBF
                # intact. Estimate merge output conservatively, then recheck
                # actual staged size and node store before any DB writes.
                staged_estimate=source["pbf_bytes"]
                if old and mode=="append":
                    staged_estimate=old_snapshot.stat().st_size if known else min(max_pbf,old_snapshot.stat().st_size+source["pbf_bytes"])
                require_store_space(ROOT,staged_estimate,reserve)
                pg_required=required_pg_bytes(staged_estimate,pg_factor,pg_floor)
                if pg_available is not None and pg_available<pg_required:
                    raise ValueError(f"PostgreSQL volume free-space preflight needs {pg_required} bytes, measured {pg_available}; increase disk or choose a smaller source/configuration")
                for kind in ("style","vector","raster"):(folder/kind).mkdir()
                staged=folder/"vector"/"source.osm.pbf"
                if old and mode=="append":
                    if known:copy_snapshot(old_snapshot,staged,deadline,max_pbf);merge_stats=None
                    else:merge_stats=merge_snapshots(old_snapshot,SOURCE,staged,max_pbf,deadline)
                else:copy_snapshot(SOURCE,staged,deadline,max_pbf);merge_stats=None
                snapshot=inspect_pbf(staged,max_bytes=max_pbf,deadline=deadline,inspect_seconds=inspect_seconds)
                if mode=="replace" or not old:
                    if snapshot["sha256"]!=source["sha256"]:raise RuntimeError("Input changed during staging")
                elif sha256(SOURCE,deadline)!=source["sha256"]:raise RuntimeError("Input changed during merge")
                node_store,flat_estimate=osmium_thematic.node_index_plan(snapshot,0 if node_mode=="flat" else cache,max_flat)
                require_store_space(ROOT,flat_estimate,reserve)
                pg_required=required_pg_bytes(snapshot["pbf_bytes"],pg_factor,pg_floor)
                if pg_available is not None and pg_available<pg_required:
                    raise ValueError(f"Actual merged snapshot needs PostgreSQL free-space budget {pg_required} bytes, measured {pg_available}")
                print("Import resource plan:",json.dumps({"pbf_limit_bytes":max_pbf,"pbf_bytes":snapshot["pbf_bytes"],"node_store":node_store,
                      "flat_nodes_estimate_bytes":flat_estimate,"pg_required_estimate_bytes":pg_required,"pg_measured_free_bytes":pg_available,
                      "job_timeout_secs":job_seconds}),flush=True)
                phase("stage_snapshot")
                terrain=prepare_dem(bbox,folder/"raster",effective_settings,manual,deadline=deadline,cache_dir=ROOT/".dem-cache",reserve=reserve+flat_estimate)
                require_store_space(ROOT,flat_estimate,reserve)
                if dem_fallback:terrain.update(requested_mode=settings["dem_mode"],reason=dem_fallback)
                terrain["bbox"]=bbox
                for pattern in ("*.geojson","*.fgb"):
                    for vector in (folder/"raster").glob(pattern):
                        vector.rename(folder/"vector"/vector.name)
                configure_generation(g,folder,bbox,terrain)
                phase("prepare_terrain_and_config")
                write_json(folder/"source.json",source_payload(snapshot,bbox,profile))
                (folder/"source.sha256").write_text(snapshot["sha256"]+"\n")
                # Schema names are generated internally. Preserve all old
                # active data through complete new importer and DEM success.
                cur.execute("INSERT INTO region_control.staged VALUES (%s)",(g,))
                for name in schemas(g):
                    cur.execute(sql.SQL("CREATE SCHEMA {}; REVOKE ALL ON SCHEMA {} FROM PUBLIC").format(sql.Identifier(name),sql.Identifier(name)))
                conn.commit();created=True
                index=node_store
                index_file=folder/"osmium-nodes.bin"
                if node_store=="sparse_file_array":index+=","+str(index_file)
                print("Starting native Osmium pg COPY and thematic PostGIS partitions",flush=True)
                osmium_details=osmium_thematic.run(cur,schemas(g)[3],staged,folder,snapshot,index,deadline,
                    strict=settings["osmium_error_policy"]=="fail")
                if index_file.exists():index_file.unlink()
                print("Osmium rendering/accounting:",json.dumps(osmium_details,ensure_ascii=False),flush=True)
                phase("osmium_thematic")
                contour_details=contour_store.install(cur,schemas(g)[2],folder/"vector",terrain,deadline)
                phase("render_preparation")
                remaining(deadline)
                ensure_reader(cur,password)
                roots,leaves=osmium_thematic.expected_tables()
                cur.execute(sql.SQL("GRANT USAGE ON SCHEMA {} TO region_reader").format(sql.Identifier(schemas(g)[3])))
                cur.execute(sql.SQL("GRANT SELECT ON {} TO region_reader").format(sql.SQL(",").join(
                    osmium_thematic.qualified(schemas(g)[3],name) for name in sorted(roots|(leaves-{osmium_thematic.QUARANTINE})))))
                contour_store.grant_reader(cur,schemas(g)[2],terrain)
                tables=("planet_osm_point","planet_osm_line","planet_osm_polygon")
                probes=[sql.SQL("EXISTS (SELECT 1 FROM {}.{} LIMIT 1)").format(sql.Identifier(schemas(g)[3]),sql.Identifier(t)) for t in tables]
                cur.execute(sql.SQL("SELECT {}").format(sql.SQL(" OR ").join(probes)))
                if not cur.fetchone()[0]:raise RuntimeError("No renderable geometry after import")
                managed_inventory=inventory(cur,g)
                osmium_thematic.validate_inventory(cur,schemas(g)[3],managed_inventory,contour_store.expected_relations(schemas(g)[2],terrain))
                phase("reader_and_validation")
                state={"render_mode":"direct","stage_seconds":timings,"generation":g,"inputs":inputs,"snapshot":snapshot,"bbox":bbox,"selected_input_union_bbox":source_union,"resources":{"pbf_limit_bytes":max_pbf,"node_store":node_store,"flat_nodes_estimate_bytes":flat_estimate,"pg_required_estimate_bytes":pg_required,"pg_measured_free_bytes":pg_available,"job_timeout_secs":job_seconds},"bbox_basis":"explicit REGION_BBOX" if override is not None else "union of input selected extents","settings":settings,"terrain":terrain,"merge":merge_stats,"inventory":managed_inventory}
                if dem_recovery:
                    if old.get("example_project_scope"):state["example_project_scope"]=old["example_project_scope"]
                    state["dem_recovery_from"]=old["generation"]
                elif expected_generation or (old and old.get("example_project_scope")):state["example_project_scope"]=g
                if contour_details:state["contours"]=contour_details
                state["artifacts"]=artifact_records(folder,terrain,deadline)
                osmium_details["style_routes"]=osmium_thematic.style_routes(json.loads((HERE/"config.json").read_text()))
                state["osmium"]=osmium_details
                write_json(folder/"manifest.json",state)
                if expected_generation:
                    # Only a successfully committed Compose selection is
                    # reusable. Failed stages never register historical data.
                    cur.execute("""CREATE TABLE IF NOT EXISTS region_control.compose_history(
                        generation text PRIMARY KEY, manifest jsonb NOT NULL)""")
                    cur.execute("""INSERT INTO region_control.compose_history(generation,manifest) VALUES(%s,%s)
                        ON CONFLICT(generation) DO UPDATE SET manifest=EXCLUDED.manifest""",(old["generation"],Json(old)))
                cur.execute("INSERT INTO region_control.active VALUES (true,%s,%s) ON CONFLICT(singleton) DO UPDATE SET magic=EXCLUDED.magic,manifest=EXCLUDED.manifest",(MAGIC,Json(state)))
                cur.execute("DELETE FROM region_control.staged WHERE generation=%s",(g,))
                conn.commit();active_committed=True
                publish_pointer(g)
                analyze_active_generation(conn,g,deadline,analyze_target)
                print("Ready generation",g,"mode","direct","bounds",bbox,"terrain",terrain.get("coverage_fraction"),"stage_seconds",json.dumps(timings),flush=True)
                # Retire only old managed data. A stale renderer should be
                # stopped before importing; launcher does so.
                if old and not automatic and not retry_old_terrain and old.get("settings",{}).get("import_profile","flex")=="osmium":
                    if cleanup_generation(conn,old["generation"],old["inventory"]):
                        cur.execute("SELECT to_regclass('region_control.compose_history')")
                        if cur.fetchone()[0]:
                            cur.execute("DELETE FROM region_control.compose_history WHERE generation=%s",(old["generation"],))
                        conn.commit()
                elif old:print("Previous active generation preserved",old["generation"],flush=True)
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
