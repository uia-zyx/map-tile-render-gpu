#!/usr/bin/env python3
"""Generate a read-only style for an EXISTING classic osm2pgsql database.

No database connection, DDL, SQL text, PBF import or credential handling.
"""
import argparse
import json
from pathlib import Path
import sys
import math
ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/"examples"))
from direct_styles import classic_styles

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--schema",default="public")
    parser.add_argument("--output",type=Path,required=True)
    parser.add_argument("--view",nargs=3,type=float,metavar=("LON","LAT","ZOOM"))
    args=parser.parse_args()
    view=None
    if args.view:
        lon,lat,zoom=args.view
        if not (all(math.isfinite(x) for x in args.view) and -180<=lon<=180 and -85.05112878<=lat<=85.05112878 and 0<=zoom<=22):
            parser.error("--view must be valid lon lat zoom (0..22)")
        view={"lon":lon,"lat":lat,"zoom":zoom}
    try:
        config=classic_styles(json.loads((ROOT/"examples/config.json").read_text()),args.schema,view)
        # Exclusive create: do not overwrite the user's current style.
        with args.output.open("x",encoding="utf-8") as f:json.dump(config,f,ensure_ascii=False,indent=2);f.write("\n")
    except (ValueError,OSError) as exc:parser.error(str(exc))
    print("Created style:",args.output)
if __name__=="__main__":main()
