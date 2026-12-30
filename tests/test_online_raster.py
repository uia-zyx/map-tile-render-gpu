"""Focused archive safety tests for the curated Natural Earth converter."""
import pathlib
import stat
import math
import subprocess
import sys
import tempfile
import unittest
import zipfile

SCRIPT = pathlib.Path(__file__).resolve().parents[1] / "src/project/online_raster.py"
MEMBER = "SR_50M.tif"
EXPECTED = [MEMBER, "SR_50M.prj", "SR_50M.tfw", "SR_50M.README.html", "SR_50M.VERSION.txt"]

class OnlineRasterArchiveTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if subprocess.run([sys.executable, "-c", "from osgeo import gdal"], capture_output=True).returncode:
            raise unittest.SkipTest("GDAL Python bindings unavailable")

    def rejected(self, fill):
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            archive, output = root / "input.zip", root / "overview.tif"
            with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as z:
                fill(z)
            result = subprocess.run([sys.executable, "-I", str(SCRIPT), str(archive), MEMBER, str(output)],
                                    capture_output=True, timeout=20)
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse(output.exists())
            self.assertFalse((root / "source.tif").exists(), result.stderr.decode(errors="replace"))

    def test_path_escape(self):
        def fill(z):
            for name in EXPECTED:
                z.writestr(name if name != MEMBER else "../SR_50M.tif", b"bad")
        self.rejected(fill)

    def test_duplicate(self):
        def fill(z):
            for name in EXPECTED:
                z.writestr(name, b"bad")
            z.writestr(MEMBER, b"another")
        self.rejected(fill)

    def test_symlink(self):
        def fill(z):
            for name in EXPECTED:
                if name == MEMBER:
                    entry = zipfile.ZipInfo(name)
                    entry.create_system = 3
                    entry.external_attr = (stat.S_IFLNK | 0o777) << 16
                    z.writestr(entry, b"/etc/passwd")
                else:
                    z.writestr(name, b"bad")
        self.rejected(fill)

    def test_known_georeferenced_raster_preserves_extent(self):
        from osgeo import gdal, osr
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            original = root / "input.tif"
            ds = gdal.GetDriverByName("GTiff").Create(str(original), 10800, 5400, 1, gdal.GDT_Byte)
            srs = osr.SpatialReference()
            srs.ImportFromEPSG(4326)
            ds.SetProjection(srs.ExportToWkt())
            ds.SetGeoTransform((-180.0, 1/30, 0, 90.0, 0, -1/30))
            ds.GetRasterBand(1).Fill(137)
            ds = None
            archive, output = root / "input.zip", root / "overview.tif"
            with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as z:
                z.write(original, MEMBER)
                for name in EXPECTED:
                    if name != MEMBER:
                        z.writestr(name, b"ignored sidecar")
            subprocess.run([sys.executable, "-I", str(SCRIPT), str(archive), MEMBER, str(output)],
                           capture_output=True, timeout=30, check=True)
            out = gdal.Open(str(output))
            self.assertEqual((out.RasterXSize, out.RasterYSize, out.RasterCount), (4096, 2048, 1))
            self.assertEqual(out.GetSpatialRef().GetAuthorityCode(None), "4326")
            self.assertEqual(out.GetRasterBand(1).ReadRaster(2048, 1024, 1, 1), bytes([137]))
            for actual, expected in zip(out.GetGeoTransform(), (-180, 360/4096, 0, 90, 0, -180/2048)):
                self.assertTrue(math.isclose(actual, expected, abs_tol=1e-8))
            out = None

    def test_expansion(self):
        def fill(z):
            for name in EXPECTED:
                if name == MEMBER:
                    with z.open(name, "w") as file:
                        for _ in range(65):
                            file.write(b"\0" * (1024 * 1024))
                else:
                    z.writestr(name, b"bad")
        self.rejected(fill)

if __name__ == "__main__":
    unittest.main()
