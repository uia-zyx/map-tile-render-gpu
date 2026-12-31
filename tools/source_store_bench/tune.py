#!/usr/bin/env python3
"""Lossless source-fetch experiments; no tile cache or renderer."""
import argparse
import hashlib
import json
from pathlib import Path
import random
import time

from bench import (ClickhouseHTTP, Parquet, canonical, digest, envelope, expected,
                   overlap, partitions, rows_for_generation, stats, tile_bbox,
                   validate_and_time, workload, xyz, file_size)


def read_varuint(buf,pos):
    """ClickHouse unsigned LEB128 String length; reject truncated/overflow."""
    value=0
    for shift in range(0,70,7):
        if pos>=len(buf):raise ValueError("truncated RowBinary VarUInt")
        b=buf[pos];pos+=1
        if shift==63 and b>1:raise ValueError("overflow RowBinary VarUInt")
        value|=(b&127)<<shift
        if not b&128:return value,pos
    raise ValueError("overflow RowBinary VarUInt")


def rowbinary_strings(buf,max_field=64*1024*1024,max_rows=1_000_000):
    """Exactly three non-null String fields: id, props, raw WKB."""
    pos=0;rows=[]
    while pos<len(buf):
        if len(rows)>=max_rows:raise ValueError("RowBinary rows exceed bound")
        fields=[]
        for _ in range(3):
            n,pos=read_varuint(buf,pos)
            if n>max_field or n>len(buf)-pos:
                raise ValueError("RowBinary field exceeds bound or truncated")
            fields.append(buf[pos:pos+n]);pos+=n
        rows.append((fields[0].decode("utf-8"),fields[1].decode("utf-8"),fields[2]))
    return rows


class BinaryCH(ClickhouseHTTP):
    label="clickhouse_rowbinary"
    def query(self,c,b):
        cells=[cell for cell,(bound,_) in self.groups.items() if overlap(bound,b)]
        if not cells:
            self.last_wire_bytes=0
            return []
        x1,y1,x2,y2=b
        cell_expr=",".join(self.quote(cell) for cell in cells)
        query=f"""SELECT id,props,wkb FROM bench_features
          WHERE cell IN ({cell_expr}) AND xmin<={x2!r} AND xmax>={x1!r}
          AND ymin<={y2!r} AND ymax>={y1!r} SETTINGS max_threads={self.threads} FORMAT RowBinary"""
        response=self.request(c,query)
        self.last_wire_bytes=len(response)
        return rowbinary_strings(response)


def home_cell(b,z,path):
    """Conservative containing XYZ cell or centroid cell with extent sidecar."""
    if path=="centroid":
        x,y=xyz((b[0]+b[2])/2,(b[1]+b[3])/2,z)
    elif path=="covering":
        while z:
            x,y=xyz(b[0],b[3],z)
            xx,yy=xyz(b[2],b[1],z)
            if (x,y)==(xx,yy):break
            z-=1
        if not z:x=y=0
    else:raise ValueError("unknown home policy")
    return f"{z:02d}_{x:07d}_{y:07d}"


def partition_policy(rows,z,policy):
    groups={}
    for r in rows:
        groups.setdefault(home_cell(r["b"],z,policy),[]).append(r)
    return {cell:(envelope([r["b"] for r in group]),group)
            for cell,group in sorted(groups.items())}


def morton(x,y):
    # 22-bit tile coords fit exactly in a 44-bit Morton key.
    result=0
    for i in range(22):result|=((x>>i)&1)<<(2*i);result|=((y>>i)&1)<<(2*i+1)
    return result


class TunedParquet(Parquet):
    """Same lossless feature columns, scalar bbox plus true covering metadata."""
    def __init__(self,path,groups,rowgroup,codec,order,threads=1):
        super().__init__(path,None,groups,threads)
        self.rowgroup,self.codec,self.order=rowgroup,codec,order
        self.label=path.name
    def build(self,rows):
        import pyarrow as pa
        import pyarrow.parquet as pq
        self.path.mkdir()
        for cell,(extent,items) in self.groups.items():
            if self.order=="morton":
                key=lambda r:(morton(*xyz((r["b"][0]+r["b"][2])/2,(r["b"][1]+r["b"][3])/2,22)),r["id"])
            else:key=lambda r:(r["b"][0],r["b"][1],r["id"])
            if self.order!="input":items=sorted(items,key=key)
            schema=pa.schema([("feature_id",pa.string()),("properties_json",pa.string()),
                ("geometry_wkb",pa.binary()),("xmin",pa.float64()),("ymin",pa.float64()),
                ("xmax",pa.float64()),("ymax",pa.float64())],
                metadata={b"geo":canonical({"version":"1.1.0","primary_column":"geometry_wkb",
                    "columns":{"geometry_wkb":{"encoding":"WKB",
                     "geometry_types":sorted({r["geom"].geom_type for r in items}),
                     "bbox":envelope([r["b"] for r in items]),"covering":{"bbox":{k:[k] for k in ("xmin","ymin","xmax","ymax")}}}}}).encode()})
            data=pa.Table.from_pylist([dict(feature_id=r["id"],properties_json=r["props"],geometry_wkb=r["wkb"],
                     **dict(zip(("xmin","ymin","xmax","ymax"),r["b"]))) for r in items],schema=schema)
            out=self.path/(cell+".parquet")
            out.parent.mkdir(parents=True,exist_ok=True)
            pq.write_table(data,out,compression=self.codec,row_group_size=self.rowgroup,
                           use_dictionary=getattr(self,"dictionary_columns",True),write_statistics=True)
        (self.path/"partitions.json").write_text(canonical({cell:extent for cell,(extent,_) in self.groups.items()}))
        self.bytes=file_size(self.path)
    def query(self,c,b):
        files=[str(self.path/(cell+".parquet")) for cell,(extent,_) in self.groups.items() if overlap(extent,b)]
        if not files:return []
        x1,y1,x2,y2=b
        return [(i,p,bytes(g)) for i,p,g in c.execute(
            """SELECT feature_id,properties_json,geometry_wkb FROM read_parquet(?)
            WHERE xmin<=? AND xmax>=? AND ymin<=? AND ymax>=?""",
            (files,x2,x1,y2,y1)).fetchall()]


class NativeExactParquet(TunedParquet):
    def __init__(self,path,groups,rowgroup,codec,order,extension):
        super().__init__(path,groups,rowgroup,codec,order)
        self.extension=extension
        self.label=path.name+"_native_exact"
    def open(self):
        c=super().open()
        # Explicit preinstalled extension only; no runtime network/install.
        c.execute("LOAD '"+str(self.extension).replace("'","''")+"'")
        return c
    def query(self,c,b):
        files=[str(self.path/(cell+".parquet")) for cell,(extent,_) in self.groups.items() if overlap(extent,b)]
        if not files:return []
        x1,y1,x2,y2=b
        return [(i,p,bytes(g)) for i,p,g in c.execute(
            """SELECT feature_id,properties_json,geometry_wkb FROM read_parquet(?)
            WHERE xmin<=? AND xmax>=? AND ymin<=? AND ymax>=?
            AND ST_Intersects(ST_GeomFromWKB(geometry_wkb),ST_MakeEnvelope(?,?,?,?))""",
            (files,x2,x1,y2,y1,x1,y1,x2,y2)).fetchall()]


def exact_interleaved(engines,qs,rows,repeats):
    import shapely
    from shapely.geometry import box
    handles=[]; values={e.label:{q["name"]:[] for q in qs} for e in engines};rng=random.Random(582)
    oracle={q["name"]:digest([(r["id"],r["props"],r["wkb"]) for r in rows
        if overlap(r["b"],q["bbox"]) and shapely.intersects(r["geom"],box(*q["bbox"]))]) for q in qs}
    try:
        for e in engines:handles.append((e,e.open()))
        for i in range(-1,repeats):
            ordered=list(qs);rng.shuffle(ordered)
            for q in ordered:
                order=list(handles);rng.shuffle(order)
                region=box(*q["bbox"])
                for e,h in order:
                    t=time.perf_counter(); result=e.query(h,q["bbox"])
                    if not isinstance(e,NativeExactParquet):
                        result=[r for r in result if shapely.intersects(shapely.from_wkb(r[2]),region)]
                    elapsed=(time.perf_counter()-t)*1000
                    if digest(result)!=oracle[q["name"]] or len(result)!=len(q["oracle"]["exact_ids"]):
                        raise AssertionError(f"Exact source mismatch: {e.label}, {q['name']}")
                    if i>=0:values[e.label][q["name"]].append(elapsed)
    finally:
        for e,h in handles:e.close(h)
    return {key:{q:stats(items) for q,items in by.items()} for key,by in values.items()}

def qset(rows,src):
    # Dense and median actual z14–20, plus wide to verify full set integrity.
    qs=[q for q in workload(rows,src["bbox"]) if
        (q["zoom"] in (14,16,18,20) and q["category"] in ("dense","median")) or q["name"]=="wide-source"]
    return qs


def run_interleaved(engines,qs,repeats):
    handles=[]; values={e.label:{q["name"]:[] for q in qs} for e in engines};wire={}
    rng=random.Random(7119)
    try:
        for e in engines:handles.append((e,e.open()))
        # one warm read + exact digest; ensures full coverage for all candidates.
        for q in qs:
            for e,h in handles:validate_and_time(e,h,q)
        for rep in range(repeats):
            ordered=list(qs);rng.shuffle(ordered)
            for q in ordered:
                order=list(handles);rng.shuffle(order)
                for e,h in order:
                    values[e.label][q["name"]].append(validate_and_time(e,h,q))
                    if hasattr(e,"last_wire_bytes"):wire.setdefault(e.label,{})[q["name"]]=e.last_wire_bytes
    finally:
        for e,h in handles:e.close(h)
    return {key:{q:dict(fetch=stats([x[0] for x in items]),fetch_exact=stats([x[1] for x in items]),
                wire_bytes=wire.get(key,{}).get(q)) for q,items in by.items()} for key,by in values.items()}


def run(args):
    rows,src=rows_for_generation(args.generation,args.pbf,14,args.repair_invalid)
    qs=qset(rows,src)
    args.out.mkdir(parents=True,exist_ok=False)
    result={"pbf_sha256":src["pbf_sha256"],"row_count":len(rows),"repaired_invalid":src["repaired_invalid"],
            "repeats":args.repeats,"workloads":{q["name"]:{
                "candidate_count":q["oracle"]["count"],"exact_count":len(q["oracle"]["exact_ids"]),
                "payload_bytes":q["oracle"]["payload_bytes"],"digest":q["oracle"]["digest"]} for q in qs}}
    if args.clickhouse_only:
        groups=partitions(rows)
        engines=[ClickhouseHTTP(args.out/"json",args.ch_url,groups,1),BinaryCH(args.out/"binary",args.ch_url,groups,1)]
        result["clickhouse"]=run_interleaved(engines,qs,args.repeats)
    else:
        configs=[
            (10,"centroid",256,"zstd","x"),
            (12,"centroid",256,"zstd","x"),
            (14,"centroid",256,"zstd","x"),
            (16,"centroid",256,"zstd","x"),
            (12,"covering",256,"zstd","x"),
            (14,"covering",256,"zstd","x"),
            (16,"covering",256,"zstd","x"),
            (14,"covering",1024,"zstd","morton"),
            (14,"covering",128,"zstd","morton"),
            (14,"covering",256,"snappy","morton"),
        ]
        engines=[]; builds={}
        # Include previous actual nested bbox benchmark source as baseline.
        if args.baseline:
            baseline=Parquet(args.baseline,None,partitions(rows),1)
            baseline.label="previous_nested_z14"
            engines.append(baseline)
            builds[baseline.label]={"bytes":file_size(args.baseline),"partition_count":len(baseline.groups)}
        for z,policy,rg,codec,order in configs:
            label=f"z{z}_{policy}_rg{rg}_{codec}_{order}"
            groups=partition_policy(rows,z,policy)
            e=TunedParquet(args.out/label,groups,rg,codec,order)
            t=time.perf_counter();e.build(rows);elapsed=time.perf_counter()-t
            builds[label]={"bytes":e.bytes,"partition_count":len(groups),"build_s":round(elapsed,3),
                           "files_by_query":{q["name"]:sum(overlap(b,q["bbox"]) for b,_ in groups.values()) for q in qs}}
            engines.append(e)
            print("built",label,builds[label],flush=True)
        result["parquet_builds"]=builds
        result["parquet"]=run_interleaved(engines,qs,args.repeats)
        (args.out/"result.json").write_text(json.dumps(result,indent=2))
        if args.spatial_extension:
            # Pick the best two scalar layouts by measured median of dense
            # high-z fetch p50 (not a single favorable tile).
            ranked=sorted([e for e in engines if isinstance(e,TunedParquet)],key=lambda e:
                sum(result["parquet"][e.label][q["name"]]["fetch"]["p50_ms"] for q in qs
                    if q["zoom"] in (14,16,18,20) and q["category"]=="dense"))
            candidates=ranked[:2]
            exact_engines=[]
            for e in candidates:
                exact_engines+=[e,NativeExactParquet(e.path,e.groups,e.rowgroup,e.codec,e.order,args.spatial_extension)]
            result["native_exact"]=exact_interleaved(exact_engines,qs,rows,args.repeats)
    (args.out/"result.json").write_text(json.dumps(result,indent=2))
    print("Validated all candidates:",args.out/"result.json",flush=True)


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--generation",required=True,type=Path)
    p.add_argument("--pbf",required=True,type=Path)
    p.add_argument("--out",required=True,type=Path)
    p.add_argument("--baseline",type=Path,help="previous nested bbox partitioned parquet from bench.py")
    p.add_argument("--clickhouse-only",action="store_true")
    p.add_argument("--spatial-extension",type=Path,help="explicit trusted preinstalled DuckDB Spatial .duckdb_extension")
    p.add_argument("--ch-url",default="http://127.0.0.1:8123")
    p.add_argument("--repair-invalid",action="store_true")
    p.add_argument("--repeats",type=int,default=5)
    a=p.parse_args()
    if not 1<=a.repeats<=30:p.error("repeats 1..30")
    run(a)
