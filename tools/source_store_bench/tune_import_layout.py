#!/usr/bin/env python3
"""Measure importer-like family-separated equirectangular layouts."""
import argparse
import json
from pathlib import Path
import time

from bench import envelope, overlap, rows_for_generation
from tune import TunedParquet,NativeExactParquet,exact_interleaved,qset


def eq_home(b,zmax):
    """Match current OSM storage converter: containing equirectangular home."""
    for z in range(zmax,-1,-1):
        n=1<<z
        x=lambda v:min(n-1,max(0,int((v+180)*n/360)))
        y=lambda v:min(n-1,max(0,int((v+90)*n/180)))
        if x(b[0])==x(b[2]) and y(b[1])==y(b[3]):
            return z,x(b[0]),y(b[1])
    raise AssertionError("world cell missing")


def eq_bounds(z,x,y):
    n=1<<z
    return [-180+x*360/n,-90+y*180/n,-180+(x+1)*360/n,-90+(y+1)*180/n]


def importer_groups(rows,z,pruning):
    tmp={}
    for r in rows:
        cell=eq_home(r["b"],z)
        key=r["layer"]+"/part-z%02d-x%05d-y%05d-000000"%cell
        tmp.setdefault(key,(cell,[]))[1].append(r)
    return {key:((eq_bounds(*cell) if pruning=="nominal" else envelope([r["b"] for r in items])),items)
            for key,(cell,items) in sorted(tmp.items())}


def physical_metadata(path):
    import pyarrow.parquet as pq
    files=list(path.rglob("*.parquet"))
    groups=[]
    for f in files:
        m=pq.ParquetFile(f).metadata
        groups.extend(m.row_group(i) for i in range(m.num_row_groups))
    return dict(max_rowgroup_rows=max(g.num_rows for g in groups),
                max_rowgroup_uncompressed_bytes=max(g.total_byte_size for g in groups),
                largest_file_bytes=max(f.stat().st_size for f in files),
                median_file_bytes=sorted(f.stat().st_size for f in files)[len(files)//2])

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--generation",required=True,type=Path)
    p.add_argument("--pbf",required=True,type=Path)
    p.add_argument("--out",required=True,type=Path)
    p.add_argument("--spatial-extension",required=True,type=Path)
    p.add_argument("--repair-invalid",action="store_true")
    p.add_argument("--repeats",type=int,default=5)
    a=p.parse_args()
    if not 1<=a.repeats<=30:p.error("repeats 1..30")
    rows,src=rows_for_generation(a.generation,a.pbf,14,a.repair_invalid)
    a.out.mkdir(parents=True,exist_ok=False)
    qs=qset(rows,src)
    configs=[(8,8192,"input"),(12,8192,"input"),(14,8192,"input"),
             (12,1024,"morton"),(14,1024,"morton"),(16,1024,"morton"),(14,256,"morton")]
    engines=[]; builds={}
    for z,rg,order in configs:
        label=f"eq_z{z}_rg{rg}_{order}"
        groups=importer_groups(rows,z,"nominal")
        e=TunedParquet(a.out/label,groups,rg,"zstd",order)
        # Match current importer codec + dictionary selection.
        e.dictionary_columns=["feature_id"]
        t=time.perf_counter();e.build(rows);elapsed=time.perf_counter()-t
        native=NativeExactParquet(e.path,groups,rg,"zstd",order,a.spatial_extension)
        native.label=label+"_nominal"
        engines.append(native)
        builds[native.label]={"bytes":e.bytes,"parts":len(groups),"build_s":round(elapsed,3),
            "files_by_query":{q["name"]:sum(overlap(b,q["bbox"]) for b,_ in groups.values()) for q in qs},
            **physical_metadata(e.path)}
        # Identical on-disk files, candidate list uses validated full extent.
        if (z,rg,order) in ((12,8192,"input"),(14,1024,"morton")):
            tight=importer_groups(rows,z,"actual")
            extent=NativeExactParquet(e.path,tight,rg,"zstd",order,a.spatial_extension)
            extent.label=label+"_actual_extent"
            engines.append(extent)
            builds[extent.label]={"bytes":e.bytes,"parts":len(tight),"build_s":round(elapsed,3),
                "files_by_query":{q["name"]:sum(overlap(b,q["bbox"]) for b,_ in tight.values()) for q in qs},
                **physical_metadata(e.path)}
        print(label,builds[native.label],flush=True)
    stats=exact_interleaved(engines,qs,rows,a.repeats)
    result={"pbf_sha256":src["pbf_sha256"],"row_count":len(rows),"repeats":a.repeats,
        "workload":{q["name"]:{"candidate_count":q["oracle"]["count"],"exact_count":len(q["oracle"]["exact_ids"])}
                 for q in qs},"builds":builds,"warm_native_exact":stats,
        "method":"family-separated equirectangular containing home, ZSTD + feature_id dictionary; normalized bounded in-memory construction; streaming LRU fragmentation not simulated"}
    (a.out/"result.json").write_text(json.dumps(result,indent=2))
    print("Validated every exact payload digest:",a.out/"result.json",flush=True)


if __name__=="__main__":main()
