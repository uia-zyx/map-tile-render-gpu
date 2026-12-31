"""Sole new Osmium thematic importer contract; legacy reuse remains compatible."""
import importlib
import json
import os
from pathlib import Path
import unittest
from unittest.mock import patch
import osmium_thematic as theme

m=importlib.import_module("import")


class Theme(unittest.TestCase):
    def test_default_and_explicit_profiles(self):
        with patch.dict(os.environ,{"DEM_MODE":"off"},clear=True):
            self.assertEqual(m.settings_from_env()[2]["import_profile"],"osmium")
            self.assertEqual(m.settings_from_env()[2]["osmium_error_policy"],"report")
        with patch.dict(os.environ,{"DEM_MODE":"off","OSM_IMPORT_PROFILE":"osmium"},clear=True):
            settings=m.settings_from_env()[2]
            self.assertEqual(settings["import_profile"],"osmium")
            self.assertEqual(settings["osmium_error_policy"],"report")
        with patch.dict(os.environ,{"DEM_MODE":"off","OSM_IMPORT_PROFILE":"osmium","OSM_OSMIUM_ERROR_POLICY":"fail"},clear=True):
            self.assertEqual(m.settings_from_env()[2]["osmium_error_policy"],"fail")
        with patch.dict(os.environ,{"DEM_MODE":"off","OSM_IMPORT_PROFILE":"flex","IMPORT_MODE":"auto"},clear=True):
            self.assertEqual(m.settings_from_env()[2]["import_profile"],"osmium")
        with patch.dict(os.environ,{"DEM_MODE":"off","OSM_IMPORT_PROFILE":"flex","IMPORT_MODE":"replace"},clear=True):
            with self.assertRaisesRegex(ValueError,"New Flex imports are retired"):m.settings_from_env()
        with patch.dict(os.environ,{"OSM_IMPORT_PROFILE":"typo"},clear=True):
            with self.assertRaises(ValueError):m.settings_from_env()
    def test_partition_inventory_unique_and_complete(self):
        roots,leaves=theme.expected_tables()
        self.assertEqual(len(roots),6)
        self.assertEqual(len(leaves),30)
        self.assertFalse(roots&leaves)
        self.assertEqual(len(theme.expected_edges()),len(roots)+len(leaves)-len(theme.PARENTS)-1)
        self.assertIn("osm_buildings",leaves)
        self.assertIn("osm_building_parts",leaves)
        self.assertIn("osm_roads_secondary",leaves)
        self.assertIn("osm_forests",leaves)
        self.assertIn("osm_invalid_geometry",leaves)
    def test_style_mapping_preserves_inherited_filters(self):
        config = Path(__file__).parent / "config.json"
        if not config.is_file():
            config = Path(__file__).parent.parent / "import/config.json"
        draft=json.loads(config.read_text())
        routes=theme.style_routes(draft)
        self.assertEqual(len(routes),37)
        self.assertEqual(routes["major-roads"]["physical_leaf"],"osm_roads_major")
        self.assertIn({"op":"eq","column":"kind","value":"road"},routes["major-roads"]["effective_filters"])
        self.assertIn({"op":"eq","column":"overview","value":"yes"},routes["overview-major-roads"]["effective_filters"])
        self.assertEqual(routes["forest"]["physical_leaf"],"osm_forests")
        self.assertIsNone(routes["other-areas"]["physical_leaf"])
        self.assertIsNone(routes["local-poi"]["physical_leaf"])
    def test_sparse_location_index_is_bounded(self):
        snap={"counts":{"nodes":100_000},"max_node_id":14_000_000_000}
        self.assertEqual(theme.node_index_plan(snap,64,1_000_000_000),("sparse_mmap_array",0))
        self.assertEqual(theme.node_index_plan(snap,0,1_000_000_000),("sparse_file_array",3_200_000+64*1024**2))
        with self.assertRaises(ValueError):theme.node_index_plan(snap,0,1_000_000)
    def test_provenance_never_spoofs_flex(self):
        snap={"sha256":"a"*64,"pbf_bytes":1,"replication_timestamp":None,"actual_node_bbox":[0,0,1,1]}
        old=m.source_payload(snap,[0,0,1,1])
        new=m.source_payload(snap,[0,0,1,1],"osmium")
        self.assertIn("Flex",old["import_method"])
        self.assertIn("Osmium Tool 1.18.0",new["import_method"])
        self.assertNotEqual(old["import_method"],new["import_method"])


if __name__=="__main__":unittest.main()
