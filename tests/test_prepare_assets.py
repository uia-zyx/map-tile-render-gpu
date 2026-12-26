"""Offline safety tests. The official archive/font binaries are not in Git."""
import io
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
import urllib.request
import zipfile

from tools import prepare_assets as a


class PrepareAssetsTests(unittest.TestCase):
    def test_exact_hashes_match_native_font_catalog(self):
        labels = (a.ROOT / 'src/labels.rs').read_text(encoding='utf-8')
        for name, checksum in a.FILES.items():
            self.assertIn(f'"{name}"=>"{checksum}"', labels)
        self.assertEqual(len(a.FILES), 9)
        self.assertTrue(all('univers' not in name.lower() for name in a.FILES))

    def test_wrong_archive_never_invokes_extractor(self):
        with patch.object(a.subprocess, 'run') as run:
            with self.assertRaisesRegex(a.AssetError, 'SHA-256 mismatch'):
                a.static_extract(b'not the verified publisher archive')
            run.assert_not_called()

    def test_publisher_redirect_allowlist(self):
        handler = a.PublisherRedirect()
        req = urllib.request.Request(a.FONT_URL)
        self.assertEqual(handler.redirect_request(req, None, 302, '', {}, a.FONT_CDN).full_url, a.FONT_CDN)
        for url in ('https://example.com/fonts.zip', 'http://gistoolkit.com/download/fonts.zip', a.FONT_CDN+'?other'):
            with self.assertRaises(a.AssetError):
                handler.redirect_request(req, None, 302, '', {}, url)

    def test_offline_preparation_copies_one_owned_source_library_only(self):
        with TemporaryDirectory() as td, patch.object(a, 'download_archive') as download:
            store = Path(td)/'store'
            self.assertEqual(a.prepare([store], a.ROOT/'examples/presets', False, None), 0)
            library = store/'style/builtin-library'
            self.assertEqual(sum(p.is_file() for p in library.rglob('*')), 91)
            manifest = json.loads((library/'symbols/manifest.json').read_text())
            self.assertEqual(len(manifest['items']),84)
            for item in manifest['items']:
                filename = item['file']
                self.assertEqual((library/'symbols'/filename).read_bytes(), (a.ROOT/'examples/presets/symbols'/filename).read_bytes())
            self.assertFalse((store/'style/fonts').exists())
            self.assertFalse((store/'projects').exists())
            self.assertFalse((store/'vector').exists())
            download.assert_not_called()

    def test_already_verified_fonts_skip_archive_and_extractor(self):
        # Synthetic bytes are explicitly not the publisher files; replacing
        # this test's local hash table lets us check the idempotent branch.
        fixture = {'Ch122.ttf': b'unrelated unit fixture'}
        with TemporaryDirectory() as td, patch.object(a,'FILES',{name:a.digest(data) for name,data in fixture.items()}), \
             patch.object(a,'download_archive') as download, patch.object(a,'static_extract') as extract:
            store=Path(td)/'store';fontdir=store/'style/fonts/historical';fontdir.mkdir(parents=True)
            for name,data in fixture.items(): (fontdir/name).write_bytes(data)
            before=(fontdir/'Ch122.ttf').stat().st_mtime_ns
            self.assertEqual(a.prepare([store],a.ROOT/'examples/presets',True,Path('/no-such-official.zip')),0)
            self.assertEqual((fontdir/'Ch122.ttf').stat().st_mtime_ns,before)
            self.assertEqual((fontdir/'Ch122.ttf').read_bytes(),fixture['Ch122.ttf'])
            download.assert_not_called();extract.assert_not_called()

    def test_different_custom_asset_preserved_and_reported(self):
        with TemporaryDirectory() as td, patch.object(a,'download_archive') as download:
            store=Path(td)/'store';target=store/'style/builtin-library/russian-topo.json';target.parent.mkdir(parents=True)
            target.write_bytes(b'custom operator style')
            before=target.stat().st_mtime_ns
            self.assertEqual(a.prepare([store],a.ROOT/'examples/presets',False,None),2)
            self.assertEqual(target.read_bytes(),b'custom operator style')
            self.assertEqual(target.stat().st_mtime_ns,before)
            self.assertTrue((target.parent/'symbols/manifest.json').is_file())
            download.assert_not_called()

    def test_symlink_preserved_and_no_clobber(self):
        with TemporaryDirectory() as td:
            root=Path(td);target=root/'real.txt';target.write_bytes(b'custom')
            link=root/'linked.txt'
            try:link.symlink_to(target)
            except OSError:self.skipTest('no symlink support')
            self.assertEqual(a.install_new(link,b'new',1024),'conflict')
            self.assertEqual(target.read_bytes(),b'custom')
            with self.assertRaises(a.AssetError):a.safe_dir(link)
            self.assertEqual(a.install_new(target,b'custom',1024),'identical')
            self.assertEqual(a.install_new(target,b'new',1024),'conflict')
            self.assertEqual(target.read_bytes(),b'custom')

    def test_static_extractor_exact_arguments_and_bad_font_fingerprint(self):
        def fake_run(cmd,**kwargs):
            self.assertEqual(cmd[0],'trusted-innoextract')
            self.assertTrue(cmd[-1].endswith('/Setup.exe') or cmd[-1].endswith('\\Setup.exe'))
            names=[cmd[i+1] for i,value in enumerate(cmd) if value=='--include']
            self.assertEqual(set(names),set(a.FILES))
            dest=Path(cmd[cmd.index('--output-dir')+1])/'fonts';dest.mkdir()
            for name in names:(dest/name).write_bytes(b'wrong TTF')
        with patch.object(a,'verified_archive',return_value=(b'installer fixture',b'readme fixture')), \
             patch.object(a.subprocess,'run',side_effect=fake_run):
            with self.assertRaisesRegex(a.AssetError,'Extracted font SHA-256 mismatch'):
                a.static_extract(b'fixture','trusted-innoextract')

    def test_static_extractor_absence_never_runs_setup(self):
        with patch.object(a,'verified_archive',return_value=(b'installer fixture',b'readme fixture')), \
             patch.object(a.subprocess,'run',side_effect=FileNotFoundError) as run:
            with self.assertRaisesRegex(a.AssetError,'Static font extraction failed'):
                a.static_extract(b'fixture','missing-innoextract')
            run.assert_called_once()
            self.assertEqual(run.call_args.args[0][0],'missing-innoextract')

    def test_both_stores_share_one_archive_extraction(self):
        fixture = {'Ch122.ttf': b'local synthetic font fixture'}
        with TemporaryDirectory() as td, patch.object(a,'FILES',{name:a.digest(data) for name,data in fixture.items()}), \
             patch.object(a,'download_archive',return_value=b'fixture archive') as download, \
             patch.object(a,'static_extract',return_value=(fixture,b'fixture readme')) as extract:
            stores=[Path(td)/'root/store',Path(td)/'examples/store']
            self.assertEqual(a.prepare(stores,a.ROOT/'examples/presets',True,None),0)
            download.assert_called_once();extract.assert_called_once()
            for store in stores:
                self.assertEqual((store/'style/fonts/historical/Ch122.ttf').read_bytes(),fixture['Ch122.ttf'])
                self.assertTrue((store/'style/builtin-library/symbols/manifest.json').is_file())

    def test_conflicting_font_does_not_trigger_replacement(self):
        with TemporaryDirectory() as td, patch.object(a,'FILES',{'Ch122.ttf':a.digest(b'expected original fixture')}), \
             patch.object(a,'download_archive') as download, patch.object(a,'static_extract') as extract:
            store=Path(td)/'store';fontdir=store/'style/fonts/historical';fontdir.mkdir(parents=True)
            target=fontdir/'Ch122.ttf';target.write_bytes(b'operator custom font')
            self.assertEqual(a.prepare([store],a.ROOT/'examples/presets',True,None),2)
            self.assertEqual(target.read_bytes(),b'operator custom font')
            download.assert_not_called();extract.assert_not_called()


if __name__ == '__main__':
    unittest.main()
