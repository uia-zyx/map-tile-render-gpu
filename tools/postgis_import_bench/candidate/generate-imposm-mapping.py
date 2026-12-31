"""Generate the tested mapping from Imposm v0.15.0's official release mapping.
Upstream mapping is Apache-2.0; this utility does not distribute it.
Verify release SHA256 da678a79663fc8f52f670417ea7efc1e94fdd359166e14cb012496fd94bfb491.
"""
import json,sys
from pathlib import Path
src,dst=map(Path,sys.argv[1:])
mapping=json.loads(src.read_text())
mapping["tags"]={"load_all":True}
mapping.pop("generalized_tables",None)
for table in mapping['tables'].values():
    if not any(x['type']=='hstore_tags' for x in table['columns']):
        table['columns'].append({"name":"tags","type":"hstore_tags"})
for name,typ in (("all_points","point"),("all_lines","linestring"),("all_polygons","polygon")):
    mapping['tables'][name]={"type":typ,"mapping":{"__any__":["__any__"]},"columns":[{"name":"osm_id","type":"id"},{"name":"geometry","type":"geometry"},{"name":"tags","type":"hstore_tags"}]}
dst.write_text(json.dumps(mapping,indent=2))
