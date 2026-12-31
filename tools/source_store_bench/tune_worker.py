#!/usr/bin/env python3
"""Measure existing persistent DuckDB worker vs private benchmark candidates."""
import argparse
import json
import os
from pathlib import Path
import random
import struct
import subprocess
import sys
import time
import shapely
from shapely.geometry import box

from bench import digest,overlap,rows_for_generation,sha,stats
from tune import qset
from tune_import_layout import importer_groups

MAX_FRAME=32*1024*1024
MAX_ROWS=20000


def decode_packet(packet):
    if not packet or packet[0]!=0 or len(packet)<5:
        raise ValueError("worker returned error or invalid packet")
    n=struct.unpack_from("<I",packet,1)[0]
    if n>MAX_ROWS:raise ValueError("too many rows")
    pos=5;rows=[]
    for _ in range(n):
        fields=[]
        for _ in range(3):
            if pos+4>len(packet):raise ValueError("truncated field length")
            size=struct.unpack_from("<I",packet,pos)[0];pos+=4
            if size>len(packet)-pos:raise ValueError("truncated field")
            fields.append(packet[pos:pos+size]);pos+=size
        rows.append((fields[0].decode("utf-8"),fields[2].decode("utf-8"),fields[1]))
    if pos!=len(packet):raise ValueError("trailing bytes")
    return rows


class Worker:
    def __init__(self,label,path,extension,binary=False,mode=None):
        self.label=label;self.binary=binary
        env=os.environ.copy();env["MAP_DUCKDB_SPATIAL_EXTENSION"]=str(extension)
        command=[sys.executable,str(path)]+([mode] if mode else [])
        self.proc=subprocess.Popen(command,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,env=env)
    def close(self):
        self.proc.stdin.close()
        self.proc.wait(timeout=20)
        if self.proc.returncode:raise RuntimeError(self.label+" worker exited nonzero")
    def query(self,request):
        self.proc.stdin.write((json.dumps(request,separators=(",",":"))+"\n").encode())
        self.proc.stdin.flush()
        if self.binary:
            h=self.proc.stdout.read(4)
            if len(h)!=4:raise ValueError("truncated frame length")
            n=struct.unpack("<I",h)[0]
            if n>MAX_FRAME:raise ValueError("frame exceeds budget")
            packet=self.proc.stdout.read(n)
            if len(packet)!=n:raise ValueError("truncated frame")
            return decode_packet(packet),n+4
        raw=self.proc.stdout.readline(MAX_FRAME+1)
        if len(raw)>MAX_FRAME:raise ValueError("line exceeds budget")
        response=json.loads(raw)
        if not response["ok"]:raise RuntimeError(str(response))
        return [(i,p,bytes.fromhex(w)) for i,w,p in response["rows"]],len(raw)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--generation",required=True,type=Path)
    p.add_argument("--pbf",required=True,type=Path)
    p.add_argument("--layout",required=True,type=Path)
    p.add_argument("--original-worker",required=True,type=Path)
    p.add_argument("--spatial-extension",required=True,type=Path)
    p.add_argument("--out",required=True,type=Path)
    p.add_argument("--zoom",type=int,default=12)
    p.add_argument("--repeats",type=int,default=5)
    p.add_argument("--repair-invalid",action="store_true")
    args=p.parse_args()
    if args.out.exists() or not 1<=args.repeats<=30:p.error("new output and repeats1..30 required")
    rows,src=rows_for_generation(args.generation,args.pbf,14,args.repair_invalid)
    groups=importer_groups(rows,args.zoom,"nominal")
    queries=[q for q in qset(rows,src) if q["category"]=="dense" or q["name"]=="wide-source"]
    requests={}
    oracle={}
    for q in queries:
        for family in ("all","line") if q["zoom"] in (18,20) else ("all",):
            key=q["name"]+"_"+family
            request={"paths":[str(args.layout/(cell+".parquet")) for cell,(bound,_) in groups.items()
                         if overlap(bound,q["bbox"]) and (family=="all" or cell.startswith(family+"/"))],
                     "predicate":"TRUE","params":[],"bbox":q["bbox"],"generation":args.generation.name}
            if not request["paths"]:continue
            if not all(Path(p).is_file() for p in request["paths"]):
                raise ValueError("missing benchmark layout part")
            requests[key]=request
            rect=box(*q["bbox"])
            exact=[(r["id"],r["props"],r["wkb"]) for r in rows if
                   (family=="all" or r["layer"]==family) and overlap(r["b"],q["bbox"])
                   and shapely.intersects(r["geom"],rect)]
            oracle[key]={"digest":digest(exact),"count":len(exact),
                         "payload_bytes":sum(len(i.encode())+len(p.encode())+len(w) for i,p,w in exact)}
    candidate=Path(__file__).with_name("worker_candidate.py")
    workers=[Worker("actual_json",args.original_worker,args.spatial_extension),
             Worker("cached_json",candidate,args.spatial_extension,mode="cached-json"),
             Worker("uncached_binary",candidate,args.spatial_extension,binary=True,mode="binary"),
             Worker("cached_binary",candidate,args.spatial_extension,binary=True,mode="cached-binary")]
    values={w.label:{k:[] for k in requests} for w in workers};wire={w.label:{} for w in workers}
    rng=random.Random(851)
    try:
        for i in range(-1,args.repeats):
            keys=list(requests);rng.shuffle(keys)
            for key in keys:
                order=list(workers);rng.shuffle(order)
                for w in order:
                    t=time.perf_counter();records,b=w.query(requests[key]);elapsed=(time.perf_counter()-t)*1000
                    if digest(records)!=oracle[key]["digest"] or len(records)!=oracle[key]["count"]:
                        raise ValueError(f"actual worker digest mismatch {w.label}: {key}")
                    if i>=0:values[w.label][key].append(elapsed);wire[w.label][key]=b
    finally:
        for w in workers:w.close()
    out={"pbf_sha256":src["pbf_sha256"],"original_worker_sha256":sha(args.original_worker),"row_count":len(rows),"repeats":args.repeats,
        "workload":oracle,"warm":{w:{k:{**stats(v),"ipc_response_bytes":wire[w][k]} for k,v in by.items()}
                                 for w,by in values.items()},
        "note":"Actual worker vs experimental equivalent private protocol, persistent process, threads2, same selected paths and ST_Intersects, full exact payload digest, no Rust rendering."}
    args.out.write_text(json.dumps(out,indent=2));print("Actual worker parity:",args.out)

if __name__=="__main__":main()
