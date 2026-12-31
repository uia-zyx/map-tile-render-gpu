"""Actual EWKB geometry and managed classification contract; system GDAL for WKB only."""
import ast
import json
import os
from pathlib import Path
import struct
import unittest
from pbf_rows import *
import pbf_rows as decoder

def managed_class_source(test_path, override):
    # The independent CI test is mounted at /test_osmium_rows.py. Do not
    # evaluate a checkout-relative fallback for that root-level file when
    # the explicit mounted managed source path is supplied.
    return Path(override) if override is not None else Path(test_path).resolve().parent.parent/"osmium_thematic.py"

class OsmiumRowsTest(unittest.TestCase):
    def test_copy_json_and_original_tag_bytes(self):
        tags={"name":"Тест \\ slash\t tab\n newline","tag:colon":"empty","map:quarter_class":"original"}
        raw=json.dumps(tags,ensure_ascii=False).encode()
        # PostgreSQL text COPY escapes the JSON escape sequences once.
        escaped=raw.replace(b"\\",b"\\\\")
        point=bytes.fromhex("0101000020E610000003D19332A9B11D40E2E82ADD5DDE4540")
        fid,wkb,result=decode_row(b"n7\t"+point.hex().encode()+b"\t"+escaped+b"\n")
        self.assertEqual(fid,"n7");self.assertEqual(tags,result)
        self.assertEqual(wkb,point[:1]+struct.pack("<I",1)+point[9:])
        with self.assertRaises(ValueError):unescape_copy(b"truncated\\")

    def test_nested_ewkb_removes_srid_not_coordinates(self):
        poly=struct.pack("<II10d",1,5,0.,0.,1.,0.,1.,1.,0.,1.,0.,0.)
        multi=bytes([1])+struct.pack("<III",0x20000006,4326,1)+bytes([1])+struct.pack("<II",0x20000003,4326)+poly
        expected=bytes([1])+struct.pack("<II",6,1)+bytes([1])+struct.pack("<I",3)+poly
        self.assertEqual(standard_wkb(multi),expected)
        g=ogr.CreateGeometryFromWkb(expected);self.assertEqual(g.GetGeometryName(),"MULTIPOLYGON");self.assertEqual(g.GetArea(),1.)
        with self.assertRaises(ValueError):standard_wkb(multi[:-1])
        with self.assertRaises(ValueError):standard_wkb(multi+b"x")
        with self.assertRaises(ValueError):standard_wkb(multi[:5]+struct.pack("<I",3857)+multi[9:])

    def test_original_id_mapping(self):
        self.assertEqual(identity("n13"),("point","n13",None))
        self.assertEqual(identity("w32"),("line","w32","a64"))
        self.assertEqual(identity("a64"),("polygon","w32","w32"))
        self.assertEqual(identity("a65"),("polygon","r32",None))

    def test_managed_class_key_order_contract(self):
        path=managed_class_source(__file__,os.environ.get("RMS_MANAGED_OSMIUM_SOURCE"))
        managed=ast.parse(path.read_text())
        keys=next(ast.literal_eval(n.value) for n in managed.body if isinstance(n,ast.Assign) and any(isinstance(t,ast.Name) and t.id=="CLASS_KEYS" for t in n.targets))
        # Compare exactly the decoder module that Python imported in this runtime.
        ours=ast.parse(Path(decoder.__file__).resolve().read_text())
        fn=next(n for n in ours.body if isinstance(n,ast.FunctionDef) and n.name=="classify")
        order=[tuple(ast.literal_eval(n.value).split()) for n in ast.walk(fn) if isinstance(n,ast.Assign) and any(isinstance(t,ast.Name) and t.id=="keys" for t in n.targets)]
        self.assertEqual(order,[keys["point"],keys["line"],keys["polygon"]])

    def test_managed_class_source_packaged_root_mount(self):
        self.assertEqual(managed_class_source("/test_osmium_rows.py","/managed_osmium_thematic.py"),Path("/managed_osmium_thematic.py"))
        self.assertEqual(managed_class_source("/repo/examples/import/storage/test_osmium_rows.py",None),Path("/repo/examples/import/osmium_thematic.py"))

    def test_area_quarter_and_special_classification(self):
        self.assertTrue(area_like({"building:part":"yes"}))
        self.assertFalse(area_like({"building":"yes","area":"no"}))
        self.assertFalse(area_like({"natural":"water","highway":"residential"}))
        self.assertTrue(area_like({"waterway":"riverbank"}))
        self.assertEqual(classify("point",{"highway":"bus_stop"}),("transport","bus_stop"))
        self.assertEqual(classify("line",{"railway":"rail"}),("rail","rail"))
        self.assertEqual(classify("polygon",{"building:part":"yes"}),("building_part","yes"))
        self.assertEqual(quarter_derived({"building:fireproof":"yes","building:material":"wood"}),("unknown","unclassified"))
        self.assertEqual(quarter_derived({"building:material":"concrete"}),("noncombustible","material_proxy:concrete"))
        self.assertEqual(quarter_derived({"place":"village"}),("rural","direct_place:village"))
        g=ogr.CreateGeometryFromWkt("POLYGON ((0 0,1 0,1 1,0 1,0 0))")
        wgs=osr.SpatialReference();wgs.ImportFromEPSG(4326);wgs.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
        merc=osr.SpatialReference();merc.ImportFromEPSG(3857);merc.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
        p=properties("polygon","w7",{"building":"yes","building:material":"concrete","map:quarter_class":"actual OSM tag"},g,osr.CoordinateTransformation(wgs,merc))
        self.assertEqual(p["tags"]["map:quarter_class"],"noncombustible")
        self.assertEqual(p["original_derived_tags"],{"map:quarter_class":"actual OSM tag"})

    def test_conservative_index_limits(self):
        self.assertEqual(node_index_plan(1,16,1<<30,1<<30,0),("sparse_mmap_array",16<<20))
        self.assertEqual(node_index_plan(1,0,1<<30,1<<30,0),("sparse_file_array",32+(64<<20)))
        with self.assertRaises(ValueError):node_index_plan(1,0,1024,1<<30,0)
        with self.assertRaises(ValueError):node_index_plan(1,0,1<<30,1024,0)

if __name__=="__main__":unittest.main()
