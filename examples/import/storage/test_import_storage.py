import json
from pathlib import Path
import tempfile
import unittest
import random
import pyarrow.parquet as pq
from import_storage import *

class StorageTest(unittest.TestCase):
    def test_cross_boundary_and_closed_bbox(self):
        for b in [[-0.1,1,0.1,2],[-10,-0.1,-9,0.1],[-179,0,179,1],[180,90,180,90]]:
            cell=home_cell(b,12)
            c=cell_bounds(cell)
            self.assertTrue(c[0]<=b[0]<=b[2]<=c[2] and c[1]<=b[1]<=b[3]<=c[3])
        self.assertEqual(home_cell([-179,0,179,1],12),(0,0,0))
    def test_partition_oracle(self):
        r=random.Random(22)
        boxes=[]
        for i in range(500):
            x=r.uniform(-180,179);y=r.uniform(-90,89)
            boxes.append([x,y,min(180,x+r.uniform(0,20)),min(90,y+r.uniform(0,20))])
        for q in boxes[:100]+[[-180,-90,180,90],[-1,-1,1,1]]:
            brute={i for i,b in enumerate(boxes) if intersects(q,b)}
            pruned={i for i,b in enumerate(boxes) if intersects(q,cell_bounds(home_cell(b,12))) and intersects(q,b)}
            self.assertEqual(brute,pruned)
    def test_metadata_and_bytes(self):
        with tempfile.TemporaryDirectory() as t:
            w=PartWriter(Path(t),12,max_open=1,batch=1)
            data=[[-1,0,1,1],[1,1,2,2],[10,10,10,10]]
            # Raw byte sequence is never transformed by partitioner.
            for i,b in enumerate(data):
                row={"feature_id":str(i),"geometry_wkb":b"\x00\x01\xff","xmin":b[0],"ymin":b[1],"xmax":b[2],"ymax":b[3],"properties_json":'{"name":"Тест","tags":{"height":"20"}}'}
                w.feed("line",b,row)
            f=w.finish();rows=[]
            for info in f:
                p=Path(t)/info["path"]
                self.assertEqual(digest(p),info["sha256"])
                meta=json.loads(pq.ParquetFile(p).schema_arrow.metadata[b"geo"])
                self.assertEqual(meta["primary_column"],"geometry_wkb")
                if p.parent.name=="line":rows+=pq.read_table(p).to_pylist()
            self.assertEqual(len(rows),3)
            self.assertTrue(all(x["geometry_wkb"]==b"\x00\x01\xff" for x in rows))
            self.assertEqual(len(click_payload(rows)),sum(1+len(str(i))+1+3+32+len(varint(len(r["properties_json"].encode())))+len(r["properties_json"].encode()) for i,r in enumerate(rows)))
    def test_config_preserves_catalog_filter_inheritance(self):
        with tempfile.TemporaryDirectory() as t:
            root=Path(t)
            create_config("0123456789abcdef","geoparquet",root,[7,43,8,44])
            config=json.loads((root/"style/config.json").read_text())
            self.assertFalse(any(l["kind"]=="postgis" for l in config["layers"]))
            overview=next(l for l in config["layers"] if l["id"]=="overview-landuse")
            f=overview["source_store"]["filter"]
            self.assertIn('"overview"',canonical(f))
            self.assertIn('"kind"',canonical(f))
            self.assertEqual(overview["path"],"../geoparquet/polygon")
    def test_bad_bbox(self):
        for b in [[-181,0,0,1],[2,1,1,1],[0,0,float("nan"),1]]:
            with self.assertRaises(ValueError):home_cell(b,8)
if __name__=="__main__":unittest.main()
