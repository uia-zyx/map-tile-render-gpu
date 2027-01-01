"""Bounded copy/download tests with tiny local fixtures; no real network/OSM import."""
import hashlib
import io
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from types import SimpleNamespace
from tools import example_store as store


class Response(io.BytesIO):
    status = 200
    def __init__(self, value, declared=None):
        super().__init__(value)
        self.headers = {'Content-Length': str(len(value) if declared is None else declared)}
    def geturl(self):
        return store.DEFAULT_URL


class ExampleStoreTest(unittest.TestCase):
    def setUp(self):
        self.temp = TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.dest = self.root / 'examples/store'
        (self.dest / 'vector').mkdir(parents=True)
        (self.root / 'src/assets').mkdir(parents=True)
        (self.root / 'src/assets/model.json').write_text('{}')
        (self.root / 'src/assets/license.md').write_text('fixture license')
        (self.dest / 'asset-manifest.json').write_text(json.dumps({'schema':1,'assets':[{'source':'src/assets','destination':'style/assets','patterns':['*.json','*.md']}]}))
    def test_asset_copy_idempotent_preserves_operator_edit(self):
        stats=store.prepare_assets(self.root);self.assertEqual(stats['copied'],2)
        self.assertEqual(store.prepare_assets(self.root,True)['matched'],2)
        target=self.dest/'style/assets/model.json';target.write_text('operator edit')
        self.assertEqual(store.prepare_assets(self.root)['preserved'],1)
        self.assertEqual(target.read_text(),'operator edit')
        self.assertFalse((self.dest/'generations').exists())
    def test_asset_symlink_refused(self):
        target=self.dest/'style'
        try:target.symlink_to(self.root/'src',target_is_directory=True)
        except OSError:self.skipTest('symlinks unsupported')
        with self.assertRaises(store.StoreError):store.prepare_assets(self.root)
    def test_default_download_verified_atomic_and_idempotent(self):
        data=b'pinned PBF fixture';target=self.dest/'vector'/store.DEFAULT_NAME
        opener=SimpleNamespace(open=lambda *a,**k:Response(data))
        with patch.object(store,'DEFAULT_BYTES',len(data)),patch.object(store,'DEFAULT_MD5',hashlib.md5(data,usedforsecurity=False).hexdigest()),patch.object(store.urllib.request,'build_opener',return_value=opener) as network:
            self.assertTrue(store.download_default(self.root));self.assertEqual(target.read_bytes(),data)
            self.assertFalse(store.download_default(self.root));network.assert_called_once()
        self.assertEqual(list(target.parent.glob('*.part')),[])
    def test_failed_checksum_leaves_no_source_or_partial(self):
        data=b'tiny';opener=SimpleNamespace(open=lambda *a,**k:Response(data))
        with patch.object(store,'DEFAULT_BYTES',len(data)),patch.object(store,'DEFAULT_MD5','0'*32),patch.object(store.urllib.request,'build_opener',return_value=opener):
            with self.assertRaises(store.StoreError):store.download_default(self.root)
        self.assertFalse((self.dest/'vector'/store.DEFAULT_NAME).exists())
        self.assertEqual(list((self.dest/'vector').iterdir()),[])
    def test_noncanonical_destination_never_downloaded(self):
        target=self.dest/'vector'/'other.osm.pbf'
        with patch.object(store.urllib.request,'build_opener') as network:
            with self.assertRaises(store.StoreError):store.download_default_to(target)
            network.assert_not_called();self.assertFalse(target.exists())
    def test_publish_never_replaces_existing_file(self):
        a=self.dest/'source.tmp';a.write_bytes(b'new')
        b=self.dest/'existing';b.write_bytes(b'preserved')
        self.assertFalse(store._publish(a,b));self.assertEqual(b.read_bytes(),b'preserved')
    def test_tracked_source_descriptor_consistent(self):
        repo=Path(__file__).resolve().parents[1]
        d=json.loads((repo/'examples/store/vector/default-source.json').read_text())
        self.assertEqual((d['filename'],d['url'],d['publisher_md5'],d['bytes']),(store.DEFAULT_NAME,store.DEFAULT_URL,store.DEFAULT_MD5,store.DEFAULT_BYTES))
        env=(repo/'examples/.env').read_text()
        self.assertIn(store.DEFAULT_NAME,env)
        # Both the new unified bootstrap and an optional legacy maintenance
        # compose use the same helper/descriptor; no latest alias as default.
        self.assertNotIn('latest.osm.pbf',env)

if __name__=='__main__':unittest.main()
