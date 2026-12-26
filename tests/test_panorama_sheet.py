"""Contract tests with fake vendor modules only; not a licensed SDK test."""
import ctypes
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
import zlib
import struct
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import panorama_sheet as p


class Frame(ctypes.Structure):
    _fields_ = [(k, ctypes.c_double) for k in ("X1","Y1","X2","Y2")]


class NativeMock:
    def __init__(self):
        self.events = []
        self.printable = True
        self.scale = 50000
        self.GENERIC_READ = 9
        self.PP_PLANE = 5
        self.DFRAME = Frame
        self.DOUBLEPOINT = Frame
        self.WTEXT = str

    def mapMessageEnable(self, flag): self.events.append(("dialogs",flag))
    def mapUseInsideThread(self, n): self.events.append(("threads",n))
    def mapOpenAnyDataPro(self, path, mode, *_):
        self.events.append(("open",mode))
        return 10
    def mapGetPrintFlag(self, *_): return self.printable
    def mapGetSiteHidePassportFlag(self, *_): return 0
    def mapGetSiteListCount(self, *_): return 1
    def mapGetSiteScale(self, *_): return self.scale
    def mapGetSiteListFrame(self, _m, _s, idx, f):
        self.events.append(("sheet",idx))
        f._obj.X2, f._obj.Y2 = 1000, 2000
        return 1
    def mapCreateAndAppendTempSitePro(self, _m, _rsc, memory):
        self.events.append(("temporary",memory))
        return 11
    def mapSetSiteScale(self, _m, _s, scale):
        self.events.append(("scale",scale))
        return 1
    def mapAddMarginalRepresentationSiteUn(self, _m, _s, frame, *_):
        self.events.append(("decorate",Path(frame).suffix))
        return 1
    def mapGetTotalBorder(self, _m, f, mode):
        self.events.append(("border",mode))
        f._obj.X1 = f._obj.Y1 = -100
        f._obj.X2, f._obj.Y2 = 1100, 2100
        return 1
    def mapPaintByFrameToFilePro(self, _m, name, _erase, _frame, w,h,*_):
        Path(name).write_bytes(p.PNG + p.chunk(b"IHDR",struct.pack(">IIBBBBB",w,h,8,2,0,0,0))
              +p.chunk(b"IDAT", zlib.compress((b"\x00"+b"\x00"*(3*w))*h))
              +p.chunk(b"IEND",b""))
        return 1
    def mapCloseData(self, _): self.events.append("close")
    def mapCloseMapAccess(self): self.events.append("release")


class Panorama(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name).resolve()
        self.inputs = self.root/"inputs"
        self.inputs.mkdir()
        (self.root/"outputs").mkdir()
        self.paths = [self.inputs/x for x in ("map.sitx","civil.rsc","civil.frm")]
        for x in self.paths: x.write_bytes(b"fixture")
        self.args = SimpleNamespace(store=str(self.root),map="map.sitx",classifier="civil.rsc",
                frame="civil.frm",job="job1",scale=50000,dpi=300,timeout=60,civilian=True)
        self.native = NativeMock()
    def tearDown(self):
        self.tmp.cleanup()
    def test_native_call_contract(self):
        out = self.root/"sheet.png"
        info = p.render_native(self.paths,out,50000,300,(self.native,)*4)
        self.assertEqual(info["pixels"], [520,283])
        self.assertIn(b"pHYs",out.read_bytes())
        self.assertEqual(self.native.events,[("dialogs",0),("threads",2),("open",9),("sheet",1),
            ("temporary",1),("scale",50000),("decorate",".frm"),("border",5),"close","release"])
        self.assertTrue(all(x.read_bytes()==b"fixture" for x in self.paths))
    def test_print_and_scale_refusal(self):
        self.native.printable=False
        with self.assertRaisesRegex(p.ExportError,"printing"): p.render_native(self.paths,self.root/"out",50000,300,(self.native,)*4)
        self.assertEqual(self.native.events[-2:],["close","release"])
        self.native.printable=True
        self.native.scale=100000
        with self.assertRaisesRegex(p.ExportError,"scale differs"): p.render_native(self.paths,self.root/"out",50000,300,(self.native,)*4)
    def test_path_controls(self):
        self.assertEqual(p.validate(self.args)[0],tuple(self.paths))
        self.args.map="../map.sitx"
        with self.assertRaises(p.ExportError): p.validate(self.args)
        self.args.map="link.sitx"
        (self.inputs/"link.sitx").symlink_to(self.paths[0])
        with self.assertRaises(p.ExportError): p.validate(self.args)
        self.args.map="map.sitx"
        self.args.civilian=False
        with self.assertRaises(p.ExportError): p.validate(self.args)
    def test_extent_budget(self):
        with self.assertRaises(p.ExportError): p.layout((0,0,1e9,1e9),(1,1,2,2),50000,300)
        with self.assertRaises(p.ExportError): p.layout((0,0,100,100),(0,0,100,100),50000,300)
    def test_invalid_output(self):
        out = self.root/"broken.png"
        out.write_bytes(p.PNG+b"bad")
        with self.assertRaises(p.ExportError): p.set_png_density(out,10,10,300)


if __name__ == "__main__":
    unittest.main()
