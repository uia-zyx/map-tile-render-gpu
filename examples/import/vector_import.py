#!/usr/bin/env python3
"""Explicit operator import of selected local vector files into the shared
PostGIS catalog used by Tegola. No renderer write credentials, no file cache
beside PostGIS, no dynamic source URLs or direct SQL supplied by a caller."""
import argparse
import hashlib
import importlib.util
import json
import math
import os
import pathlib
import re
import resource
import subprocess
import sys
import tempfile
import traceback

MAX_INPUT = 32 * 1024 * 1024
MAX_TOTAL = 128 * 1024 * 1024
MAX_ROWS = 100000
MAX_VERTICES = 250000
VERSION = "rms-vector-import-v1"
IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]{0,62}\Z")
PUBLIC_ID = re.compile(r"[A-Za-z0-9_-]{1,80}\Z")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def canonical(obj):
    return json.dumps(obj, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False)


def digest(value):
    return hashlib.sha256(value).hexdigest()


def local_adapters():
    # The source tree (or a read-only mount of its exact adapter directory)
    # supplies the same file validation used by the HTTP upload route.
    configured = os.environ.get("RMS_VECTOR_ADAPTER_DIR")
    # The container mounts this module at /app/vector_import.py, where a
    # source-tree parent[2] does not exist. Do not evaluate that default when
    # an explicit trusted adapter mount is configured.
    home = pathlib.Path(configured) if configured else pathlib.Path(__file__).resolve().parents[2] / "src/project"
    spec = importlib.util.spec_from_file_location("rms_vector_file", home / "vector_file.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return home, mod


def runtime_limits():
    resource.setrlimit(resource.RLIMIT_AS, (1024*1024*1024, 1024*1024*1024))
    resource.setrlimit(resource.RLIMIT_CPU, (180,180))
    for k,v in {"GDAL_DRIVER_PATH":"disable","GDAL_PAM_ENABLED":"NO","GDAL_CACHEMAX":"64",
                "GDAL_NUM_THREADS":"1","GDAL_DISABLE_READDIR_ON_OPEN":"EMPTY_DIR",
                "OGR_SQLITE_LOAD_EXTENSIONS":"","OGR_SQLITE_CACHE":"8",
                "OGR2OGR_USE_ARROW_API":"NO","PROJ_NETWORK":"OFF",
                "CPL_VSIL_CURL_ALLOWED_EXTENSIONS":".unsupported",
                "OPENBLAS_NUM_THREADS":"1","OMP_NUM_THREADS":"1","MKL_NUM_THREADS":"1"}.items():
        os.environ[k]=v


def read_private(source, root, fmt):
    require(source.is_file() and not source.is_symlink(), "select one physical local vector file")
    with source.open("rb") as f:raw=f.read(MAX_INPUT+1)
    require(0 < len(raw) <= MAX_INPUT, "source file exceeds 32 MiB budget")
    extension={"shapefile_zip":".zip","flatgeobuf":".fgb","geopackage":".gpkg","geojson":".geojson"}[fmt]
    dest=root/("source"+extension)
    with dest.open("xb") as f:f.write(raw)
    dest.chmod(0o400)
    return dest,digest(raw),len(raw)


def physical_layers(source, fmt, root, home, adapter):
    from osgeo import gdal
    dest,sha,size=read_private(source,root,fmt)
    gdal.SetConfigOption('GDAL_DISABLE_READDIR_ON_OPEN','EMPTY_DIR')
    if fmt in ("shapefile_zip","flatgeobuf"):
        entries,unsupported=adapter.discover(dest,fmt)
        require(unsupported==0,"some source layers have unsupported CRS, geometry or schema; inspect separately")
        return entries,sha,size
    if fmt=="geopackage":
        # Reuse the hardened SQLite schema/extension/CRS gate before GDAL
        # can interpret a supplied container.
        with dest.open("rb") as stream:header=stream.read(100)
        require(len(header)>=100 and header[:16]==b"SQLite format 3\0" and header[68:72]==b"GPKG","not a physical GeoPackage")
        raw=subprocess.check_output([sys.executable,"-I","-S",str(home/"gpkg_inspect.py"),str(dest)],
            timeout=20,stderr=subprocess.DEVNULL)
        require(len(raw)<=512*1024,"vector metadata exceeds budget")
        inspect=json.loads(raw)
        require(inspect["unsupported_layers"]==0,"some GeoPackage layers have unsupported CRS, geometry or schema")
        ds=gdal.OpenEx(str(dest),gdal.OF_VECTOR|gdal.OF_READONLY,allowed_drivers=["GPKG"],open_options=["LIST_ALL_TABLES=NO"])
        require(ds is not None and ds.GetDriver().ShortName=="GPKG","invalid GeoPackage")
        entries=[]
        for declared in inspect["layers"]:
            layer=ds.GetLayerByName(declared["name"])
            require(layer is not None,"GeoPackage layer missing")
            meta=adapter.layer_contract(layer,declared["name"])
            require(meta["source_epsg"]==declared["source_epsg"] and meta["geometry_type"]==declared["geometry_type"],"conflicting GeoPackage layer contract")
            entries.append((meta,ds,layer))
        return entries,sha,size
    # GeoJSON is strict RFC7946; an explicit custom CRS is not accepted.
    from osgeo import ogr
    value=json.loads(dest.read_bytes())
    require(isinstance(value,dict) and value.get("crs") is None and value.get("type")=="FeatureCollection","GeoJSON must be a WGS84 feature collection")
    fs=value.get("features")
    require(isinstance(fs,list) and 0<len(fs)<=MAX_ROWS and all(isinstance(f,dict) and f.get("type")=="Feature" and f.get("crs") is None for f in fs),"invalid GeoJSON feature collection")
    ds=gdal.OpenEx(str(dest),gdal.OF_VECTOR|gdal.OF_READONLY,allowed_drivers=["GeoJSON"])
    require(ds is not None and ds.GetLayerCount()==1,"invalid GeoJSON source")
    layer=ds.GetLayerByIndex(0)
    meta=adapter.layer_contract(layer,source.stem)
    require(meta["source_epsg"]==4326,"GeoJSON must use RFC7946 WGS84")
    return [(meta,ds,layer)],sha,size


def aliases(fields):
    used={"geom","src_fid","id","tags"}
    result=[]
    for f in fields:
        require(f["kind"] in {"boolean","integer","number","text"},"unsupported attribute type; convert it explicitly before import")
        name=f["name"]
        safe=name if IDENT.fullmatch(name) and not name.startswith("__rms_") and name not in used else "field_"+digest(name.encode())[:20]
        require(safe not in used,"attribute alias collision")
        used.add(safe);result.append(dict(f,column=safe))
    return result


def feature_rows(layer,meta,fields):
    from osgeo import ogr
    expected=meta["geometry_type"]
    family={"POINT":{"POINT"},"MULTIPOINT":{"MULTIPOINT"},"LINESTRING":{"LINESTRING","MULTILINESTRING"},
            "MULTILINESTRING":{"LINESTRING","MULTILINESTRING"},"POLYGON":{"POLYGON","MULTIPOLYGON"},
            "MULTIPOLYGON":{"POLYGON","MULTIPOLYGON"}}[expected]
    def vertices(g,depth=0):
        require(depth<=8,"geometry nesting exceeds limit")
        return g.GetPointCount()+sum(vertices(g.GetGeometryRef(i),depth+1) for i in range(g.GetGeometryCount()))
    total=0;points=0;count=0;ids=set();nonempty=0;hashed=hashlib.sha256()
    layer.ResetReading()
    rows=[]
    for feature in layer:
        count+=1;require(count<=MAX_ROWS,"feature budget exceeded")
        fid=feature.GetFID()
        require(type(fid) is int and fid>=0 and fid<=2**63-1 and fid not in ids,"source has no unique stable feature identifier")
        ids.add(fid)
        values=[]
        for i,field in enumerate(fields):
            v=feature.GetField(i) if feature.IsFieldSetAndNotNull(i) else None
            if v is not None:
                kind=field["kind"]
                if kind=="boolean":
                    require(v in (False,True,0,1),"invalid boolean field")
                    v=bool(v)
                elif kind=="integer":
                    require(type(v) is int and -(2**63)<=v<2**63,"invalid signed integer field")
                elif kind=="number":
                    require(type(v) in (float,int) and math.isfinite(v),"nonfinite numeric field")
                elif kind=="text":
                    require(isinstance(v,str) and "\x00" not in v and len(v.encode("utf-8"))<=65536,"unsupported or oversized text field")
            values.append(v)
        geom=feature.GetGeometryRef()
        wkb=None
        if geom is not None:
            require(not ogr.GT_HasZ(geom.GetGeometryType()) and not ogr.GT_HasM(geom.GetGeometryType()) and geom.GetGeometryName().upper() in family,"feature geometry conflicts with declared 2D geometry family")
            points+=vertices(geom);require(points<=MAX_VERTICES,"geometry position budget exceeded")
            if not geom.IsEmpty():
                require(bool(geom.IsValid()),"invalid source geometry; repair it explicitly")
                nonempty+=1
            wkb=bytes(geom.ExportToIsoWkb(ogr.wkbNDR))
        row_json=canonical([fid,*values]).encode()
        total+=len(row_json)+(len(wkb) if wkb else 0)
        require(total<=MAX_INPUT,"normalized source byte budget exceeded")
        # Digest the exact WKB, typed row and record lengths, not reprojected or
        # serialized floats. Repeated content can be registered idempotently.
        hashed.update(len(row_json).to_bytes(8,"big"));hashed.update(row_json)
        hashed.update(len(wkb or b"").to_bytes(8,"big"));hashed.update(wkb or b"")
        rows.append((fid,*values,wkb))
    require(count>0 and nonempty>0,"source contains no renderable features")
    return rows,{"rows":count,"vertices":points,"raw_bytes":total,"source_content_sha256":hashed.hexdigest()}


def discovery(args, root):
    runtime_limits()
    home, adapter=local_adapters()
    entries=[];total=0
    for i,raw in enumerate(args.input):
        path=pathlib.Path(raw)
        fmt=args.format or {".zip":"shapefile_zip",".fgb":"flatgeobuf",".gpkg":"geopackage",".geojson":"geojson"}.get(path.suffix.lower())
        require(fmt is not None,"unknown vector format; select ZIP Shapefile, FGB, GPKG or GeoJSON")
        folder=root/("input_%03d"%i);folder.mkdir(mode=0o700)
        found,sha,size=physical_layers(path,fmt,folder,home,adapter)
        total+=size;require(total<=MAX_TOTAL,"aggregate input budget exceeded")
        for meta,ds,layer in found:
            if args.layer and meta["name"]!=args.layer:continue
            fields=aliases(meta["fields"])
            layer_id="v_"+digest(canonical([sha,meta["name"],fmt]).encode())[:20]
            require(not any(e["id"]==layer_id for e in entries),"duplicate file layer")
            meta=dict(meta,id=layer_id,format=fmt,source_sha256=sha,source_file=path.name,fields=fields)
            entries.append({"id":layer_id,"meta":meta,"dataset":ds,"layer":layer})
    require(0<len(entries)<=64,"no eligible vector layer or layer count exceeds budget")
    return sorted(entries,key=lambda e:e["id"])


def load_database(args, entries, revision):
    import psycopg2
    from psycopg2 import sql
    from psycopg2.extras import execute_values, Json
    require(all(os.environ.get(key) for key in ("PGHOST","PGPORT","PGDATABASE","PGUSER","PGPASSWORD")),"set explicit dedicated writer PGHOST/PGPORT/PGDATABASE/PGUSER/PGPASSWORD")
    # libpq uses only operator-owned deployment settings. No DSN in the
    # generated configuration; the renderer references a separate read alias.
    conn=psycopg2.connect(connect_timeout=8)
    try:
        with conn:
            with conn.cursor() as cur:
                cur.execute("SET LOCAL statement_timeout='30s'; SET LOCAL lock_timeout='3s'; SET LOCAL search_path=pg_catalog,public")
                cur.execute("SELECT rolsuper,rolcreaterole,rolcreatedb FROM pg_catalog.pg_roles WHERE rolname=current_user")
                require(cur.fetchone()==(False,False,False),"writer must not be a superuser or role/database administrator")
                cur.execute("SELECT pg_catalog.has_schema_privilege(current_user,%s,'CREATE'), pg_catalog.has_schema_privilege(current_user,%s,'USAGE')",(args.schema,args.schema))
                require(cur.fetchone()==(True,True),"writer cannot create in the explicitly provisioned schema")
                cur.execute("SELECT rolsuper,rolcreaterole,rolcreatedb FROM pg_catalog.pg_roles WHERE rolname=%s",(args.reader_role,))
                require(cur.fetchone()==(False,False,False),"reader role unavailable or privileged")
                schema=sql.Identifier(args.schema);reader=sql.Identifier(args.reader_role)
                registry=sql.SQL("{}.{}").format(schema,sql.Identifier("rms_vector_imports"))
                cur.execute(sql.SQL("CREATE TABLE IF NOT EXISTS {} (revision text PRIMARY KEY, source_manifest jsonb NOT NULL)").format(registry))
                cur.execute(sql.SQL("SELECT pg_catalog.pg_advisory_xact_lock(pg_catalog.hashtextextended(%s,0))"),(args.schema+":"+revision,))
                cur.execute(sql.SQL("SELECT source_manifest FROM {} WHERE revision=%s").format(registry),(revision,))
                existing=cur.fetchone()
                physical=[]
                for e in entries:
                    m=e["meta"];kind=m["geometry_type"];epsg=m["source_epsg"]
                    geomtype={"POINT":"Point","MULTIPOINT":"MultiPoint","LINESTRING":"MultiLineString","MULTILINESTRING":"MultiLineString","POLYGON":"MultiPolygon","MULTIPOLYGON":"MultiPolygon"}[kind]
                    table="v_"+digest(canonical([revision,e["id"]]).encode())[:28]
                    table_ref=sql.SQL("{}.{}").format(schema,sql.Identifier(table))
                    cols=m["fields"];types={"text":"text","integer":"bigint","number":"double precision","boolean":"boolean"}
                    physical.append(dict(m,table=table,table_geometry_type=geomtype,table_srid=3857,**e["stats"]))
                    if existing:
                        continue
                    definitions=[sql.SQL("{} {}{}").format(sql.Identifier(f["column"]),sql.SQL(types[f["kind"]]),sql.SQL("" if f["nullable"] else " NOT NULL")) for f in cols]
                    definitions=[sql.SQL("src_fid bigint PRIMARY KEY"),*definitions,sql.SQL("geom public.geometry({},3857)").format(sql.SQL(geomtype))]
                    cur.execute(sql.SQL("CREATE TABLE {} ({})").format(table_ref,sql.SQL(", ").join(definitions)))
                    identifiers=[sql.Identifier("src_fid"),*(sql.Identifier(f["column"])for f in cols),sql.Identifier("geom")]
                    values=sql.SQL("INSERT INTO {} ({}) VALUES %s").format(table_ref,sql.SQL(",").join(identifiers)).as_string(conn)
                    geom_expr=f"public.ST_Transform(public.ST_GeomFromWKB(%s,{epsg}),3857)"
                    if geomtype.startswith("Multi") and kind!= "MULTIPOINT":
                        geom_expr="public.ST_Multi("+geom_expr+")"
                    template="("+",".join(["%s"]*(1+len(cols))+[geom_expr])+")"
                    execute_values(cur,values,e["rows"],template=template,page_size=256)
                    cur.execute(sql.SQL("CREATE INDEX ON {} USING gist(geom)").format(table_ref))
                    cur.execute(sql.SQL("ANALYZE {}").format(table_ref))
                    cur.execute(sql.SQL("GRANT SELECT ON {} TO {}").format(table_ref,reader))
                source_manifest={"format":VERSION,"revision":revision,"layers":physical}
                if existing:
                    same=lambda x:dict(x,layers=[{k:v for k,v in m.items() if k!="source_file"}for m in x["layers"]])
                    require(same(existing[0])==same(source_manifest),"existing immutable source revision conflicts")
                    source_manifest=existing[0]
                    for m in physical:
                        table_ref=sql.SQL("{}.{}").format(schema,sql.Identifier(m["table"]))
                        cur.execute(sql.SQL("SELECT count(*) FROM {}").format(table_ref))
                        require(cur.fetchone()[0]==m["rows"],"existing source row count changed; use a new source revision")
                        cur.execute(sql.SQL("GRANT SELECT ON {} TO {}").format(table_ref,reader))
                else:
                    cur.execute(sql.SQL("INSERT INTO {}(revision,source_manifest) VALUES(%s,%s)").format(registry),(revision,Json(source_manifest)))
                cur.execute(sql.SQL("GRANT USAGE ON SCHEMA {} TO {}").format(schema,reader))
                cur.execute("SELECT pg_catalog.has_schema_privilege(%s,%s,\'CREATE\')",(args.reader_role,args.schema))
                require(cur.fetchone()==(False,),"reader must not create in import schema")
                for m in physical:
                    full=args.schema+"."+m["table"]
                    cur.execute("SELECT pg_catalog.has_table_privilege(%s,%s,'SELECT'),pg_catalog.has_table_privilege(%s,%s,'INSERT,UPDATE,DELETE,TRUNCATE,TRIGGER')",(args.reader_role,full,args.reader_role,full))
                    require(cur.fetchone()==(True,False),"reader must have SELECT only")
                return source_manifest
    finally:
        conn.close()


def configuration(args,manifest):
    # Explicit field exposure only. The operator can inspect all columns via
    # the existing catalog metadata endpoint, then choose public MVT fields.
    exposure={}
    for raw in args.expose:
        layer_name,sep,field_name=raw.partition(":")
        require(bool(sep),"expose must be layer-id:field-column")
        exposure.setdefault(layer_name,set()).add(field_name)
    tables=[];sources=[];nodes=[];policy={}
    for m in manifest["layers"]:
        name=m["id"];fields=exposure.pop(name,set())
        require(len(fields)<=32 and fields<={f["column"] for f in m["fields"]},"unavailable or excessive public MVT fields")
        table={"id":name,"schema":args.schema,"table":m["table"],"geometry_column":"geom"}
        tables.append(table);sources.append({"kind":"catalog","id":name,"source_id":args.source_alias,"table_id":name})
        style={"generalize":False,"fill":[0.58,0.73,0.52,1],"stroke":[0.2,0.35,0.25,1],"width":1.5,"point":[0.18,0.39,0.28,1],"radius":4}
        nodes.append({"kind":"layer","id":name,"title":m["name"],"source_id":name,"style":style,"min_zoom":0,"max_zoom":22})
        policy[f"project/{args.project}/{name}"]=sorted(fields)
    require(not exposure,"unknown layer for public MVT field")
    return {"source_manifest":manifest,
      "catalog":{"sources":[{"id":args.source_alias,"title":"Imported vector files","dsn_env":args.reader_dsn_env,"tables":tables}]},
      "environment":{"MAP_TEGOLA_EXTERNAL_REVISIONS_JSON":canonical({args.source_alias:manifest["revision"]}),
                     "MAP_TEGOLA_PROJECT_FIELDS_JSON":canonical(policy)},
      "project":{"id":args.project,"draft":{"title":"Imported vector files","sources":sources,"nodes":nodes}}}


def publish_bundle(path, bundle):
    # The explicit output folder is newly created; never replace the
    # operator's existing configuration or its secrets.
    path=pathlib.Path(path)
    require(not path.exists() and not path.is_symlink() and path.parent.is_dir(),"choose a new bundle directory")
    with tempfile.TemporaryDirectory(prefix=".rms-vector-bundle-",dir=path.parent) as temp:
        staging=pathlib.Path(temp)/"bundle";staging.mkdir(mode=0o700)
        files={"config.json":canonical({"renderer":"auto","layers":[],"catalog":bundle["catalog"]}),
               "project.json":canonical(bundle["project"]),
               "manifest.json":canonical(bundle["source_manifest"]),
               "renderer.env":"".join(k+"='"+v+"'\n" for k,v in bundle["environment"].items())}
        for name,contents in files.items():
            f=staging/name
            with f.open("x",encoding="utf-8") as handle:handle.write(contents+"\n");handle.flush();os.fsync(handle.fileno())
            f.chmod(0o600)
        # Atomically claim this new path. Publish complete files without any
        # overwrite; the required renderer.env is linked last, so a failed
        # publication cannot start the configured Compose renderer.
        path.mkdir(mode=0o700)
        for name in ("config.json","manifest.json","project.json","renderer.env"):
            os.link(staging/name,path/name)
        fd=os.open(path,os.O_RDONLY|os.O_DIRECTORY)
        try:os.fsync(fd)
        finally:os.close(fd)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input",action="append",required=True)
    parser.add_argument("--format",choices=["shapefile_zip","flatgeobuf","geopackage","geojson"])
    parser.add_argument("--layer")
    parser.add_argument("--schema",default="rms_vector_import")
    parser.add_argument("--reader-role",default="map_reader")
    parser.add_argument("--source-alias",default="imported-vectors")
    parser.add_argument("--reader-dsn-env",default="MAP_VECTOR_READ_DSN")
    parser.add_argument("--project",default="imported-vectors")
    parser.add_argument("--expose",action="append",default=[])
    parser.add_argument("--execute",action="store_true",help="write new immutable tables using dedicated writer PG* environment")
    parser.add_argument("--bundle-dir",help="new output directory for config, source manifest, public field policy and project draft")
    args=parser.parse_args()
    require(len(args.input)<=64 and (not args.layer or len(args.input)==1),"explicit layer selection requires one input")
    require(IDENT.fullmatch(args.schema) and not args.schema.startswith("pg_") and args.schema not in {"public","information_schema"},"dedicated non-public schema required")
    require(IDENT.fullmatch(args.reader_role) and IDENT.fullmatch(args.reader_dsn_env),"invalid reader role or environment name")
    require(PUBLIC_ID.fullmatch(args.source_alias) and PUBLIC_ID.fullmatch(args.project),"invalid alias or project identifier")
    require(os.environ.get("PGUSER")!=args.reader_role,"writer and reader must be distinct")
    if args.bundle_dir:
        bundle_path=pathlib.Path(args.bundle_dir)
        require(args.execute and not bundle_path.exists() and not bundle_path.is_symlink() and bundle_path.parent.is_dir(),"bundle output must be a new directory")
    with tempfile.TemporaryDirectory(prefix="rms-vector-import-") as temp:
        # Keep GDAL's native auxiliary data inside this private directory.
        os.environ["GDAL_CONFIG_FILE"]=str(pathlib.Path(temp)/"disabled.conf")
        os.environ["CPL_TMPDIR"]=temp
        entries=discovery(args,pathlib.Path(temp))
        if not args.execute:
            print(canonical({"format":VERSION,"executed":False,"layers":[e["meta"] for e in entries]}));return
        total_raw=0;total_rows=0
        for e in entries:
            rows,stats=feature_rows(e["layer"],e["meta"],e["meta"]["fields"])
            total_raw+=stats["raw_bytes"];total_rows+=stats["rows"]
            require(total_raw<=MAX_TOTAL and total_rows<=MAX_ROWS,"aggregate source budget exceeded")
            e["rows"]=rows;e["stats"]=stats
        revision=digest(canonical({"format":VERSION,"layers":[{"meta":{k:v for k,v in e["meta"].items() if k!="source_file"},"stats":e["stats"]} for e in entries]}).encode())
        # Validate all exposure identifiers before starting the write transaction.
        preliminary={"revision":revision,"layers":[dict(e["meta"],table="pending") for e in entries]}
        configuration(args,preliminary)
        manifest=load_database(args,entries,revision)
        bundle=configuration(args,manifest)
        if args.bundle_dir:publish_bundle(args.bundle_dir,bundle)
        print(canonical(bundle))


if __name__=="__main__":
    try:main()
    except Exception as error:
        # Native/database errors may contain DSNs, paths or source values.
        # Report safe local validation descriptions and the exception class.
        if isinstance(error,ValueError) and type(error) is ValueError:
            print("Vector import refused: "+str(error),file=sys.stderr)
        else:
            # Only fixed implementation function names and line numbers,
            # never native exception messages, source values or DSNs.
            frames=[f for f in traceback.extract_tb(error.__traceback__)
                    if pathlib.Path(f.filename).name in {"vector_import.py","vector_file.py","gpkg_inspect.py"}]
            where=(" ("+frames[-1].name+":"+str(frames[-1].lineno)+")") if frames else ""
            pgcode=getattr(error,"pgcode",None)
            state=(" SQLSTATE "+pgcode) if isinstance(pgcode,str) and re.fullmatch(r"[A-Z0-9]{5}",pgcode) else ""
            print("Vector import refused: "+type(error).__name__+state+where,file=sys.stderr)
        sys.exit(2)
