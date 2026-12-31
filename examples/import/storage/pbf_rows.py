"""Pinned Osmium Tool PBF decoder; OGR is used only for WKB format/GEOS geometry validation.
Same selection, IDs and derived properties as managed thematic Osmium adapter.
No GDAL OSM driver. Only ambiguous alternate geometry representations are delayed
in a bounded-cache on-disk SQLite queue; no PostGIS dependency.
"""
from __future__ import annotations
import argparse,collections,json,math,os,re,shutil,sqlite3,struct,subprocess,sys,threading,time
from pathlib import Path
from osgeo import ogr,osr,gdal

VERSION="1.18.0"
GEOMETRY_LIMIT=128*1024*1024
MERC_LIMIT=85.0511287798066

def first(tags, keys):
    return next((tags[k] for k in keys.split() if tags.get(k)), "")

def classify(family, t):
    if family == "point":
        if t.get("highway") in {"bus_stop","elevator","platform","traffic_signals"}:
            return "transport",t["highway"]
        keys="place amenity tourism historic railway natural man_made building leisure landuse highway barrier public_transport shop office healthcare emergency aeroway power entrance sport"
    elif family == "line":
        if t.get("natural")=="coastline":return "coastline","coastline"
        keys="highway railway waterway barrier aerialway aeroway power man_made natural boundary public_transport leisure route"
    elif family == "polygon":
        if t.get("building") not in (None,"","no"):return "building",t["building"]
        if t.get("building:part") not in (None,"","no"):return "building_part",t["building:part"]
        if (t.get("natural") in {"water","bay","wetland"} or t.get("landuse") in {"reservoir","basin"} or
                t.get("waterway")=="riverbank" or t.get("leisure")=="swimming_pool" or t.get("amenity")=="fountain"):
            return "water",first(t,"natural landuse waterway leisure amenity")
        if (t.get("natural") in {"wood","grassland","scrub","heath","shrubbery"} or
                t.get("landuse") in {"forest","grass","meadow","recreation_ground","orchard"} or
                t.get("leisure") in {"park","garden","nature_reserve","golf_course"}):
            return "green",first(t,"natural landuse leisure")
        keys="landuse natural amenity leisure tourism historic aeroway man_made railway sport boundary place power public_transport shop office"
    else:return "relation",t.get("type","")
    for k in keys.split():
        if t.get(k):return ({"highway":"road","railway":"rail"}.get(k,k) if family=="line" else k),t[k]
    return "other",""

def overview(f,t,k,c,g,name,transform):
    admin=t.get("admin_level") in {"2","3","4","5","6"}
    if f=="point":return k=="place" and c in {"country","state","region","province","city","town"} and bool(name)
    if f=="line":return (k=="road" and c in {"motorway","trunk","primary","secondary"}) or (k=="rail" and c=="rail") or (k=="waterway" and c=="river") or k=="coastline" or (k=="boundary" and admin)
    if f!="polygon":return False
    # Avoid projection overflow at poles; only overview is a derived, non-authoritative attribute.
    if g.GetEnvelope()[2]<-85.0511287798066 or g.GetEnvelope()[3]>85.0511287798066:return bool(admin)
    p=g.Clone()
    if p.Transform(transform)!=0:raise ValueError("polygon projection failed")
    a=p.GetArea()
    return (k=="landuse" and c=="farmland" and a>=150000) or (k in {"green","natural"} and a>=80000) or (k=="water" and a>=25000) or (k not in {"landuse","green","natural","water","building","boundary"} and admin)

def priority(k,c,name):
    if k=="place" and c in {"city","town"}:return 100
    if k=="amenity" and c in {"hospital","clinic"}:return 98
    if k=="railway" and c in {"station","halt"}:return 96
    if k in {"natural","man_made"} and c in {"peak","spring","water_well","water_tower","lighthouse"}:return 92
    if k=="place":return 75
    if k=="road":return {"motorway":94,"trunk":90,"primary":85,"secondary":75,"tertiary":65,"residential":44}.get(c,28)
    if c in {"bench","waste_basket","bollard","kerb","tree","street_lamp","crossing","give_way"}:return 6
    return 40 if name else 15

def area_like(t):
    if t.get("area")=="no":return False
    if t.get("area")=="yes":return True
    if any(k in t for k in ("highway","barrier","railway")) or ("waterway" in t and t["waterway"]!="riverbank"):return False
    if t.get("natural") in {"coastline","cliff","ridge","tree_row"}:return False
    return any(k in t and t[k]!="no" for k in ("building","building:part","landuse","natural","leisure","amenity","tourism","historic","aeroway","man_made","sport","place","boundary","water","wetland","shop","office","healthcare")) or t.get("waterway")=="riverbank"

def quarter_derived(t):
    material=t.get("building:material","").strip().lower()
    a=t.get("building:fireproof","").strip().lower();b=t.get("fireproof","").strip().lower()
    place=t.get("place","").strip().lower()
    combustible=bool({v.strip() for v in material.split(";")} & {"wood","timber","plywood","osb","chipboard","wooden","log","straw","straw_bale","thatch","reed","bamboo","plastic"})
    if (a or b) and a in {"","yes","true","1"} and b in {"","yes","true","1"} and not combustible:return "noncombustible","explicit_fireproof_tag"
    if not a and not b and material in {"brick","stone","concrete","reinforced_concrete","masonry","concrete_block"}:return "noncombustible","material_proxy:"+material
    if place in {"town","urban_type_settlement","urban-type_settlement","urban-type settlement"}:return "urban_type","direct_place:"+place
    if place in {"village","hamlet"}:return "rural","direct_place:"+place
    return "unknown","unclassified"

def properties(family,fid,t,g,tr):
    k,c=classify(family,t)
    name=first(t,"name:ru name name:en ref" if family=="line" else "name:ru name name:en")
    tags=dict(t);collisions={}
    if k=="building" or (k=="landuse" and c in {"residential","commercial","retail","industrial","institutional","civic","education","religious"}):
        cls,basis=quarter_derived(t)
        for key,value in (("map:quarter_class",cls),("map:quarter_basis",basis)):
            if key in t:collisions[key]=t[key]
            tags[key]=value
    # Raw attrs remain in nested tags except the two explicit derived collisions,
    # whose exact original tag values are preserved separately (same PG profile).
    return {**t,"id":fid,"osm_id":int(fid[1:]),"osm_type":fid[0],"name":name,"kind":k,"category":c,
            "overview":"yes" if overview(family,t,k,c,g,name,tr) else "no",
            "label_priority":priority(k,c,first(t,"name:ru name")),"tags":tags,"original_derived_tags":collisions}

def unescape_copy(raw):
    """PostgreSQL COPY text unescape; JSON escapes survive exactly one decoding."""
    out=bytearray();i=0
    while i<len(raw):
        b=raw[i];i+=1
        if b!=92:out.append(b);continue
        if i>=len(raw):raise ValueError("truncated Osmium COPY escape")
        c=raw[i];i+=1
        special={98:8,102:12,110:10,114:13,116:9,118:11,92:92}
        if c in special:out.append(special[c])
        elif 48<=c<=55:
            digits=bytes([c])
            for _ in range(2):
                if i<len(raw) and 48<=raw[i]<=55:digits+=bytes([raw[i]]);i+=1
                else:break
            out.append(int(digits,8)&255)
        elif c==120:
            digits=b""
            for _ in range(2):
                if i<len(raw) and raw[i] in b"0123456789abcdefABCDEF":digits+=bytes([raw[i]]);i+=1
                else:break
            if not digits:raise ValueError("invalid Osmium COPY hex escape")
            out.append(int(digits,16))
        else:raise ValueError("unknown Osmium COPY escape")
    return bytes(out)

def standard_wkb(raw):
    """Remove only EPSG:4326 EWKB SRID words; retain coordinates, order and topology.
    Our renderer expects standard OGC WKB, not PostGIS EWKB. Recursively validate
    nested header lengths and geometry type to avoid truncated or hostile blobs.
    """
    mv=memoryview(raw);out=bytearray()
    def parse(i,depth=0,expected=None):
        if depth>8 or i+5>len(mv):raise ValueError("invalid EWKB geometry structure")
        endian=mv[i]
        if endian not in (0,1):raise ValueError("invalid EWKB byte order")
        e="<" if endian==1 else ">"
        typ=struct.unpack_from(e+"I",mv,i+1)[0];i+=5
        base=typ&0x1fffffff
        if base not in range(1,8) or typ&0xc0000000 or expected is not None and base!=expected:
            raise ValueError("unsupported EWKB geometry type")
        out.extend(bytes([endian]));out.extend(struct.pack(e+"I",base))
        if typ&0x20000000:
            if i+4>len(mv) or struct.unpack_from(e+"I",mv,i)[0]!=4326:raise ValueError("unexpected EWKB SRID")
            i+=4
        def count(pos):
            if pos+4>len(mv):raise ValueError("truncated EWKB count")
            n=struct.unpack_from(e+"I",mv,pos)[0];out.extend(mv[pos:pos+4]);return n,pos+4
        def coords(pos,n):
            size=16*n
            if size>len(mv)-pos:raise ValueError("truncated EWKB coordinates")
            out.extend(mv[pos:pos+size]);return pos+size
        if base==1:return coords(i,1)
        n,i=count(i)
        if base==2:return coords(i,n)
        if base==3:
            if n>(len(mv)-i)//4:raise ValueError("invalid EWKB polygon ring count")
            for _ in range(n):
                pts,i=count(i);i=coords(i,pts)
            return i
        if n>(len(mv)-i)//5:raise ValueError("invalid EWKB child count")
        for _ in range(n):i=parse(i,depth+1,{4:1,5:2,6:3}.get(base))
        return i
    if parse(0)!=len(mv):raise ValueError("extra bytes in EWKB")
    return bytes(out)

def decode_row(line):
    fields=line.removesuffix(b"\n").split(b"\t")
    if len(fields)!=3:raise ValueError("unexpected Osmium PostgreSQL export record")
    export_id=fields[0].decode("ascii")
    if not re.fullmatch(r"[nwa][1-9][0-9]{0,18}",export_id):raise ValueError("invalid Osmium feature identity")
    t=json.loads(unescape_copy(fields[2]))
    if not isinstance(t,dict) or not all(isinstance(k,str) and isinstance(v,str) for k,v in t.items()):
        raise ValueError("unexpected Osmium tag object")
    return export_id,standard_wkb(bytes.fromhex(fields[1].decode("ascii"))),t

def identity(export_id):
    n=int(export_id[1:]);prefix=export_id[0]
    if prefix=="n":return "point",export_id,None
    if prefix=="w":return "line",export_id,"a"+str(n*2)
    if n%2:return "polygon","r"+str((n-1)//2),None
    return "polygon","w"+str(n//2),"w"+str(n//2)

def bbox_of(g):
    if g is None or g.IsEmpty():return None
    env=g.GetEnvelope();b=[env[0],env[2],env[1],env[3]]
    if not all(math.isfinite(x) for x in b) or not (-180<=b[0]<=b[2]<=180 and -90<=b[1]<=b[3]<=90):return None
    return b

def is_closed(g):
    ty=g.GetGeometryName()
    if ty=="LINESTRING":
        return g.GetPointCount()>0 and g.GetPoint(0)==g.GetPoint(g.GetPointCount()-1)
    if ty=="MULTILINESTRING":
        return g.GetGeometryCount()>0 and all(is_closed(g.GetGeometryRef(i)) for i in range(g.GetGeometryCount()))
    return False

def reason_of(family,g,b):
    if g is None or g.IsEmpty():return "empty"
    if not g.IsValid():return "invalid_geometry"
    if b is None:return "invalid_geographic_bounds"
    if b[1]<-MERC_LIMIT or b[3]>MERC_LIMIT:return "outside_web_mercator"
    if g.GetGeometryName() not in {"point":{"POINT"},"line":{"LINESTRING","MULTILINESTRING"},"polygon":{"POLYGON","MULTIPOLYGON"}}[family]:
        return "geometry_family"
    return None

def render_record(family,fid,g,b,t,tr):
    # Normalize line/polygon family to the managed PostGIS ST_Multi contract.
    if family=="line" and g.GetGeometryName()=="LINESTRING":g=ogr.ForceToMultiLineString(g)
    if family=="polygon" and g.GetGeometryName()=="POLYGON":g=ogr.ForceToMultiPolygon(g)
    return {"family":family,"feature_id":fid,"geometry_wkb":bytes(g.ExportToWkb(ogr.wkbNDR)).hex(),"bbox":b,
            "properties":properties(family,fid,t,g,tr),"geometry_type":g.GetGeometryName()}

def jsonline(r):return json.dumps(r,ensure_ascii=False,separators=(",",":"),allow_nan=False)
def inspect(executable,source,timeout,threads):
    version=subprocess.check_output([executable,"--version"],text=True,timeout=10)
    if not re.search(r"^osmium version 1\.18\.0\b",version,re.M):raise ValueError("unexpected Osmium Tool version")
    raw=subprocess.check_output([executable,"fileinfo","-e","-j",str(source)],timeout=timeout,env={**os.environ,"OSMIUM_POOL_THREADS":str(threads)})
    if len(raw)>1024*1024:raise ValueError("unexpectedly large Osmium fileinfo")
    info=json.loads(raw);data=info.get("data",{});counts=data.get("count",{})
    if (info["file"]["format"]!="PBF" or info["header"].get("with_history") is not False or
        data.get("objects_ordered") is not True or data.get("multiple_versions") is not False or
        not counts.get("nodes") or counts.get("changesets")):
        raise ValueError("current ordered full OSM PBF snapshot required")
    return info

def node_index_plan(nodes,cache_mb,max_file_bytes,free_bytes,reserve_bytes):
    # Same conservative memory eligibility and file overhead as managed profile.
    estimate=max(nodes*32,16*1024**2)
    if estimate<=cache_mb*1024**2:return "sparse_mmap_array",estimate
    estimate=nodes*32+64*1024**2
    if estimate>max_file_bytes or estimate+reserve_bytes>free_bytes:
        raise ValueError("Osmium sparse location index exceeds configured flat-node budget/free reserve")
    return "sparse_file_array",estimate

def extract(source,stage,executable,policy,cache_mb,max_flat_gib,timeout,inspect_timeout,threads,reserve_gib):
    gdal.UseExceptions()
    deadline=time.monotonic()+timeout
    meta=inspect(executable,source,min(timeout,inspect_timeout),threads);source_counts=meta["data"]["count"]
    index,cache_bytes=node_index_plan(source_counts["nodes"],cache_mb,max_flat_gib*1024**3,shutil.disk_usage(stage).free,reserve_gib*1024**3)
    # Keep one small metadata record per export ID, and full geometry only for
    # ambiguous representations deferred until valid counterpart presence is known.
    queue=stage/"osmium-pairing.sqlite";db=sqlite3.connect(queue)
    db.execute("PRAGMA journal_mode=OFF");db.execute("PRAGMA synchronous=OFF");db.execute("PRAGMA cache_size=-32768");db.execute("PRAGMA temp_store=FILE")
    db.execute("CREATE TABLE candidates(id TEXT PRIMARY KEY,valid INTEGER NOT NULL,partner TEXT,pending TEXT) WITHOUT ROWID")
    wgs=osr.SpatialReference();wgs.ImportFromEPSG(4326);wgs.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    merc=osr.SpatialReference();merc.ImportFromEPSG(3857);merc.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    tr=osr.CoordinateTransformation(wgs,merc)
    counts=collections.Counter();quarantine=collections.Counter();seen=0;represented=0;unbounded=0
    def emit(record):
        nonlocal represented
        print(jsonline(record))
        if record["family"] in {"point","line","polygon"} and record["feature_id"].startswith("r"):represented+=1
        counts[record["family"]]+=1
    log=stage/"osmium-export.log";unbounded_file=stage/"osmium-unbounded-quarantine.jsonl"
    command=[executable,"export","--no-progress","--verbose","--show-errors","--output-format=pg","--add-unique-id=type_id","--index-type="+index]
    if policy=="fail":command.append("--stop-on-error")
    command.append(str(source))
    with log.open("wb") as err,unbounded_file.open("x",encoding="utf-8") as invalid:
        proc=subprocess.Popen(command,stdout=subprocess.PIPE,stderr=err,cwd=stage,env={**os.environ,"TMPDIR":str(stage),"OSMIUM_POOL_THREADS":str(threads)})
        timer=threading.Timer(max(1,deadline-time.monotonic()),proc.kill);timer.start()
        try:
            while line:=proc.stdout.readline(GEOMETRY_LIMIT+1):
                if time.monotonic()>deadline:raise TimeoutError("Osmium extraction exhausted configured job time")
                if len(line)>GEOMETRY_LIMIT:raise ValueError("one Osmium feature exceeds transfer budget; no publication")
                eid,wkb,t=decode_row(line);family,fid,partner=identity(eid)
                g=ogr.CreateGeometryFromWkb(wkb)
                b=bbox_of(g);reason=reason_of(family,g,b)
                pending=None
                if reason:
                    quarantine[reason]+=1
                    diagnostic={"family":"quarantine","feature_id":eid,"geometry_wkb":wkb.hex(),"bbox":b,
                                "properties":{"id":fid,"osm_type":fid[0],"osm_id":int(fid[1:]),"tags":t,"reason":reason},"geometry_type":g.GetGeometryName() if g else "UNKNOWN"}
                    if b is not None:emit(diagnostic)
                    else:invalid.write(jsonline(diagnostic)+"\n");unbounded+=1
                else:
                    # Preserve exactly the managed selection:
                    # line: non-closed/non-area/boundary or absent valid area;
                    # area: relation, area-like way, or absent valid line.
                    ambiguous=partner is not None and ((family=="line" and is_closed(g) and area_like(t) and "boundary" not in t) or (family=="polygon" and not area_like(t)))
                    record=render_record(family,fid,g,b,t,tr)
                    if ambiguous:pending=jsonline(record)
                    else:emit(record)
                db.execute("INSERT INTO candidates VALUES (?,?,?,?)",(eid,reason is None,partner,pending))
                seen+=1
                if seen%8192==0:db.commit()
            if proc.wait()!=0:
                err.flush()
                tail=summary_tail(log);incomplete=re.findall(r"Found (\d+) incomplete relation\(s\)",tail)
                if incomplete:raise RuntimeError(f"Osmium strict rejected {incomplete[-1]} incomplete relations; active generation preserved")
                raise RuntimeError("Osmium export failed; active generation preserved")
        finally:
            timer.cancel()
            if proc.poll() is None:proc.kill();proc.wait()
    db.commit()
    suppressed=0
    for payload,valid_partner in db.execute("SELECT a.pending,coalesce(b.valid,0) FROM candidates a LEFT JOIN candidates b ON a.partner=b.id WHERE a.pending IS NOT NULL"):
        if time.monotonic()>deadline:raise TimeoutError("Osmium pairing exhausted configured job time")
        if valid_partner:suppressed+=1
        else:emit(json.loads(payload))
    db.close();queue.unlink()
    if not unbounded:unbounded_file.unlink()
    tail=summary_tail(log);writes=re.findall(r"Wrote (\d+) features?\.",tail);errors=re.findall(r"Encountered (\d+) errors?\.",tail)
    if not writes or not errors or int(writes[-1])!=seen or (policy=="fail" and int(errors[-1])):
        raise RuntimeError("Osmium parser diagnostic accounting mismatch")
    if seen!=sum(counts.values())+unbounded+suppressed or represented>source_counts.get("relations",0):
        raise RuntimeError("Osmium selected feature accounting mismatch")
    incomplete=re.findall(r"Found (\d+) incomplete relation\(s\)",tail)
    return {"tool_version":VERSION,"error_policy":policy,"exported_features":seen,"export_geometry_errors":int(errors[-1]),
            "incomplete_relations_reported":int(incomplete[-1]) if incomplete else None,"render_rows":{f:counts[f] for f in ("point","line","polygon")},
            "quarantined_geometry":dict(quarantine),"unbounded_quarantine":unbounded,"suppressed_alternate_representations":suppressed,
            "source_counts":source_counts,"source_relation_count":source_counts.get("relations",0),"represented_relation_ids":represented,
            "relations_not_rendered":source_counts.get("relations",0)-represented,
            "node_index":index,"node_index_estimate_bytes":cache_bytes,"osmium_pool_threads":threads,
            "relation_policy":"Osmium area relations only; other relation topology remains in original PBF, not synthesized",
            "tag_policy":"all exported tags preserved; derived quarter tag collisions retained separately"}

def summary_tail(path):
    with path.open("rb") as f:
        f.seek(max(0,path.stat().st_size-65536));return f.read().decode(errors="replace")

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("source",type=Path);p.add_argument("--stage",type=Path,required=True)
    p.add_argument("--osmium",default="osmium");p.add_argument("--error-policy",choices=("report","fail"),default="report")
    p.add_argument("--cache-mb",type=int,default=1024);p.add_argument("--max-flat-gib",type=int,default=256)
    p.add_argument("--timeout",type=int,default=10800);p.add_argument("--inspect-timeout",type=int,default=900)
    p.add_argument("--threads",type=int,default=2);p.add_argument("--reserve-gib",type=int,default=1)
    a=p.parse_args()
    if not (0<=a.cache_mb<=65536 and 1<=a.max_flat_gib<=4096 and 60<=a.timeout<=604800 and 1<=a.inspect_timeout<=10800 and 1<=a.threads<=64 and 1<=a.reserve_gib<=1024):
        raise ValueError("invalid Osmium resource limits")
    result=extract(a.source.resolve(strict=True),a.stage.resolve(strict=True),a.osmium,a.error_policy,a.cache_mb,a.max_flat_gib,a.timeout,a.inspect_timeout,a.threads,a.reserve_gib)
    with (a.stage/"osmium-diagnostics.json").open("x",encoding="utf-8") as f:
        f.write(jsonline(result)+"\n");f.flush();os.fsync(f.fileno())
    print(jsonline(result),file=sys.stderr)
if __name__=="__main__":main()
