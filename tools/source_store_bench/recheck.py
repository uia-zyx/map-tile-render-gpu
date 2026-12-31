#!/usr/bin/env python3
"""Read-only interleaved warm recheck of source stores built by bench.py."""
import argparse
import json
import os
from pathlib import Path
import random

from bench import (ClickhouseHTTP, Parquet, Postgis, partitions, rows_for_generation,
                   stats, validate_and_time, workload)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--generation",type=Path,required=True)
    p.add_argument("--pbf",type=Path,required=True)
    p.add_argument("--stores",type=Path,required=True)
    p.add_argument("--result",type=Path,required=True)
    p.add_argument("--dsn",default=os.getenv("BENCH_PG_DSN"))
    p.add_argument("--ch-url",default=os.getenv("BENCH_CH_URL","http://127.0.0.1:8123"))
    p.add_argument("--repeats",type=int,default=5)
    p.add_argument("--partition-zoom",type=int,default=14)
    p.add_argument("--repair-invalid",action="store_true")
    args=p.parse_args()
    if not args.dsn or not 1<=args.repeats<=30:
        p.error("dedicated local DSN and repeats 1..30 required")
    if args.result.exists():
        p.error("choose a new result file")
    rows,src=rows_for_generation(args.generation,args.pbf,args.partition_zoom,args.repair_invalid)
    groups=partitions(rows)
    queries=[q for q in workload(rows,src["bbox"]) if
             q["zoom"] in (14,18,20) and q["category"] in ("sparse","dense")]
    engines=[Postgis(args.stores/"postgis",args.dsn,groups,1),
             ClickhouseHTTP(args.stores/"clickhouse-http",args.ch_url,groups,1),
             Parquet(args.stores/"parquet",None,groups,1)]
    handles=[]
    values={e.label:{q["name"]:[] for q in queries} for e in engines}
    wire={}
    rng=random.Random(938)
    try:
        for e in engines: handles.append((e,e.open()))
        # Warm each representative query through all three sources.
        for q in queries:
            for e,h in handles:validate_and_time(e,h,q)
        for rep in range(args.repeats):
            ordered=list(queries);rng.shuffle(ordered)
            for q in ordered:
                order=list(handles);rng.shuffle(order)
                for e,h in order:
                    values[e.label][q["name"]].append(validate_and_time(e,h,q))
                    if isinstance(e,ClickhouseHTTP):wire[q["name"]]=e.last_wire_bytes
    finally:
        for e,h in handles:e.close(h)
    data={
        "source_sha256":src["pbf_sha256"],"row_count":len(rows),
        "partition_count":len(groups),"repeats":args.repeats,
        "workload":{
            q["name"]:dict(bbox=q["bbox"],candidate_count=q["oracle"]["count"],
                exact_count=len(q["oracle"]["exact_ids"]),digest=q["oracle"]["digest"],
                canonical_payload_bytes=q["oracle"]["payload_bytes"],
                clickhouse_http_response_bytes=wire[q["name"]])
            for q in queries},
        "warm":{key:{q:dict(fetch=stats([x[0] for x in items]),
                            fetch_exact=stats([x[1] for x in items]))
                   for q,items in by.items()} for key,by in values.items()}
    }
    args.result.write_text(json.dumps(data,indent=2))
    print("Validated interleaved warm recheck:",args.result)

if __name__=="__main__":main()
