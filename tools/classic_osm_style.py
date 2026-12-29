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
sys.path.insert(0,str(ROOT/"examples/scripts"))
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
        if not (all(math.isfinite(x) for x in args.view) and -180<=lon<=180 and -85.05112878<=lat<=85.05112878 and 0<=zoom<=22 and zoom.is_integer()):
            parser.error("--view must be valid lon lat and integer zoom (0..22)")
        view={"lon":lon,"lat":lat,"zoom":int(zoom)}
    try:
        config=classic_styles(json.loads((ROOT/"examples/import/config.json").read_text()),args.schema,view)
        background=args.output.with_name(args.output.stem+"-background.geojson")
        for layer in config["layers"]:
            if layer["id"] in ("paper-color","paper-background"):
                layer["path"]=background.name
        # The static paper mask is an original bundled asset, not a fourth
        # database table. Keep it alongside the generated config. Never
        # overwrite either an existing style or an existing asset.
        if args.output.exists() or args.output.is_symlink() or background.exists() or background.is_symlink():
            raise FileExistsError("Output style or paper asset already exists")
        created=[]
        try:
            with background.open("xb") as f:
                created.append(background)
                f.write((ROOT/"examples/import/paper-background.geojson").read_bytes())
            with args.output.open("x",encoding="utf-8") as f:
                created.append(args.output)
                json.dump(config,f,ensure_ascii=False,indent=2);f.write("\n")
        except Exception:
            for path in reversed(created):path.unlink()
            raise
    except (ValueError,OSError) as exc:parser.error(str(exc))
    print("Created style:",args.output,"and paper asset:",background)
if __name__=="__main__":main()
