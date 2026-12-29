import json
from pathlib import Path
import unittest
from direct_styles import classic_styles,TABLES

class DirectStyleTest(unittest.TestCase):
    def setUp(self):
        self.base=json.loads((Path(__file__).parent.parent/"import/config.json").read_text())

    def test_exact_three_tables_and_no_missing_leaves(self):
        for config in (self.base,classic_styles(self.base,"osm_data")):
            source=config["catalog"]["sources"][0]
            self.assertEqual({t["table"] for t in source["tables"]},set(TABLES.values()))
            self.assertTrue(all(t["geometry_column"]=="way" for t in source["tables"]))
            leaves=[]
            def walk(nodes):
                for n in nodes:
                    if n["kind"]=="group":walk(n["children"])
                    else:leaves.append(n["layer_id"])
            for t in config["catalog"]["trees"]:walk(t["nodes"])
            expected={l["id"] for l in config["layers"] if l["kind"]=="postgis"}
            self.assertEqual(set(leaves),expected)
            self.assertEqual(len(leaves),len(expected))
            self.assertNotIn("mid-buildings",expected)
            self.assertIn("buildings",expected)
            self.assertIn("overview-major-roads",expected)
        self.assertNotIn("mid-buildings",{l["id"] for l in self.base["layers"]})

    def test_classic_cli_copies_paper_asset_without_overwriting(self):
        import subprocess,sys,tempfile
        root=Path(__file__).resolve().parents[2]
        with tempfile.TemporaryDirectory() as temp:
            path=Path(temp)/"custom.json"
            command=[sys.executable,str(root/"tools/classic_osm_style.py"),"--output",str(path),"--view","37.62","54.19","12"]
            subprocess.run(command,check=True)
            data=json.loads(path.read_text())
            self.assertIsInstance(data["view"]["zoom"],int)
            self.assertEqual(data["view"]["zoom"],12)
            fractional=Path(temp)/"fractional.json"
            self.assertNotEqual(subprocess.run([sys.executable,str(root/"tools/classic_osm_style.py"),"--output",str(fractional),"--view","37.62","54.19","12.5"],capture_output=True).returncode,0)
            self.assertFalse(fractional.exists())
            paper=[layer for layer in data["layers"] if layer["id"] in ("paper-color","paper-background")]
            self.assertEqual(len(paper),2)
            self.assertEqual(paper[0]["path"],paper[1]["path"])
            asset=path.parent/paper[0]["path"]
            self.assertEqual(asset.read_bytes(),(root/"examples/import/paper-background.geojson").read_bytes())
            original=path.read_bytes()
            self.assertNotEqual(subprocess.run(command,capture_output=True).returncode,0)
            self.assertEqual(path.read_bytes(),original)
            self.assertTrue(asset.exists())

    def test_classic_point_query_keeps_actual_tags(self):
        config=classic_styles(self.base)
        points=next(t for t in config["catalog"]["trees"] if t["table_id"]=="points")
        symbols=next(n for n in points["nodes"] if n["layer_id"]=="poi")
        pairs=set()
        def walk(v):
            if isinstance(v,dict):
                if v.get("op")=="eq":pairs.add((v["column"],v["value"]))
                for x in v.values():walk(x)
            elif isinstance(v,list):
                for x in v:walk(x)
        walk(symbols)
        self.assertTrue({("man_made","water_well"),("historic","monument"),("highway","bus_stop"),("building","church"),("amenity","bench"),("landuse","cemetery")}<=pairs)
        self.assertFalse(any("military" in p for p in pairs))
    def test_classic_schema_only_safe_identifiers(self):
        for value in ("x;DROP TABLE a","pg_catalog","pg_test","information_schema","a.b"):
            with self.assertRaises(ValueError):classic_styles(self.base,value)

    def test_classic_filter_columns_are_standard_scalar_fields(self):
        config=classic_styles(self.base)
        filters=[]
        def walk(v):
            if isinstance(v,dict):
                if "column" in v:filters.append(v["column"])
                for x in v.values():walk(x)
            elif isinstance(v,list):
                for x in v:walk(x)
        walk(config["catalog"]["trees"])
        self.assertLessEqual(set(filters),{"way_area","natural","landuse","leisure","waterway","building","highway","railway","boundary","admin_level","place","amenity","tourism","man_made","historic"})
        self.assertNotIn("kind",filters)
        self.assertNotIn("category",filters)

if __name__=="__main__":unittest.main()
