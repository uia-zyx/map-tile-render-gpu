"""Optional actual DuckDB Spatial integration test of benchmark cache invalidation."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


@unittest.skipUnless(os.environ.get("MAP_DUCKDB_SPATIAL_EXTENSION"),
                     "requires explicit preinstalled DuckDB Spatial extension")
class TestActualSchemaCache(unittest.TestCase):
    def test_same_path_replacement(self):
        import pyarrow as pa
        import pyarrow.parquet as pq
        import shapely
        from shapely.geometry import Point
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/"source.parquet"
            pq.write_table(pa.Table.from_pylist([dict(feature_id="n1",
                geometry_wkb=shapely.to_wkb(Point(1,2)),xmin=1.,ymin=2.,
                xmax=1.,ymax=2.,properties_json="{}")]),p)
            request={"paths":[str(p.resolve())],"predicate":"TRUE","params":[],
                     "bbox":[0.,0.,3.,3.],"generation":"same"}
            worker=subprocess.Popen([sys.executable,str(Path(__file__).with_name("worker_candidate.py")),
                "cached-json"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
            try:
                def query():
                    worker.stdin.write(json.dumps(request)+"\n")
                    worker.stdin.flush()
                    return json.loads(worker.stdout.readline())
                first=query()
                self.assertEqual(first,query())
                self.assertTrue(first["ok"])
                self.assertEqual(len(first["rows"]),1)
                replacement=p.with_suffix(".replace")
                pq.write_table(pa.Table.from_pylist([dict(feature_id="x",bad="schema")]),replacement)
                os.replace(replacement,p)
                self.assertEqual(query(),{"ok":False,"code":"schema"})
            finally:
                worker.stdin.close()
                worker.wait(timeout=10)
                worker.stdout.close()


if __name__=="__main__":unittest.main()
