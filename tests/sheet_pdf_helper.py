"""Bounded deterministic PDF helper regression; no network or renderer binary.
Test actual native tile→GDAL TIFF→PDF strips, searchable text and print dimensions.
For optional full-size test: SHEET_PDF_LARGE=1 /usr/bin/python3 tests/sheet_pdf_helper.py.
"""
import importlib.util,itertools,os,re,subprocess,tempfile
from pathlib import Path
from PIL import Image,ImageChops,ImageDraw
from osgeo import gdal
ROOT=Path(__file__).resolve().parents[1]
spec=importlib.util.spec_from_file_location("sheet_layout",ROOT/"src/server/api/sheet_layout.py")
s=importlib.util.module_from_spec(spec);spec.loader.exec_module(s)
def command(*args):return subprocess.check_output(args,text=True)
def png_filter0_parity():
    import zlib
    for channels in (3,4):
        for width,rows in ((1,1),(1025,64),(790,60)):
            stride=width*channels
            data=bytes(i%256 for i in range(stride*rows))
            expected=b"".join(b"\0"+data[i:i+stride] for i in range(0,len(data),stride))
            for source in (data,bytearray(data)):
                output=s.png_filter0_rows(source,stride,rows)
                assert output==expected and zlib.compress(output,5)==zlib.compress(expected,5)
    try:s.png_filter0_rows(b"short",12,2)
    except ValueError:pass
    else:raise AssertionError("incomplete strip accepted")
    print("PASS exact RGB/RGBA zero-filter rows including hidden RGB and incomplete strip rejection",flush=True)
def native_mosaic_parity():
    """Compare single raw and legacy independent PNG source through real GDAL.
    The alpha and channel gradients deliberately cross all internal seams."""
    with tempfile.TemporaryDirectory() as work:
        prior=os.getcwd();os.chdir(work)
        try:
            p=s.native_projection_plan(20908,[8470000.,4800000.,8473200.,4802800.],790,700)
            a,b,c,d=p["tile_range"]
            width,height=(c-a+1)*256,(d-b+1)*256
            mosaic=Image.new("RGBA",(width,height))
            for y in range(b,d+1):
                for x in range(a,c+1):
                    tile=Image.frombytes("RGBA",(256,256),bytes(v for py in range(256) for px in range(256)
                        for v in ((x+px)%256,(y+py)%256,(px+py)%256,(x+y+px+2*py)%256)))
                    tile.save(f"tile-{x}-{y}.png")
                    mosaic.paste(tile,((x-a)*256,(y-b)*256))
            p["map_rect"]=[0,0,790,700]
            s.vrt(p)
            old=gdal.Open("map.tif")
            before=old.ReadRaster();transform=old.GetGeoTransform();crs=old.GetProjection();old=None
            os.unlink("map.tif")
            mosaic_path=Path("mosaic.rgba");mosaic_path.write_bytes(mosaic.tobytes())
            # No PNGs remain: real single-source warp cannot fall back.
            for tile in Path(".").glob("tile-*.png"):tile.unlink()
            s.vrt(p)
            new=gdal.Open("map.tif")
            assert new.ReadRaster()==before
            assert new.GetGeoTransform()==transform and new.GetProjection()==crs
            new=None
            # Real GDAL→large WMS PNG, including a partial final strip.
            # The direct raw RGBA path must preserve all channels; opaque
            # composition retains Pillow's exact alpha and background rule.
            for transparent in (True,False):
                bg=(193,57,216)
                s.write_wms(dict(plan=p,tile_count=(c-a+1)*(d-b+1),scale=25000,
                    transparent=transparent,background=bg))
                ds=gdal.Open("map.tif")
                raw=ds.ReadRaster(0,0,790,700,buf_type=gdal.GDT_Byte,band_list=[1,2,3,4],
                    buf_pixel_space=4,buf_line_space=790*4,buf_band_space=1)
                expected=Image.frombytes("RGBA",(790,700),bytes(raw));ds=None
                if not transparent:expected=Image.alpha_composite(Image.new("RGBA",expected.size,bg+(255,)),expected)
                with Image.open("map.png") as actual:
                    assert actual.size==expected.size and actual.tobytes()==expected.tobytes()
            print("PASS projected WMS strip PNG RGBA/opaque composition and final short strip",flush=True)
            # A damaged raw spool is an error, never a partial map.
            mosaic_path.write_bytes(b"short")
            try:s.vrt(p)
            except ValueError as e:assert "length" in str(e)
            else:raise AssertionError("incomplete raw mosaic accepted")
            print("PASS single RGBA mosaic equals legacy projected RGBA, including seams and transparency",flush=True)
        finally:os.chdir(prior)
def verify(n):
    with tempfile.TemporaryDirectory() as work:
        prior=os.getcwd();os.chdir(work)
        try:
            request=dict(template="soviet",center=[37.6405,54.1994],pixels=n,scale=25000,dpi=300,series="custom",
                title="Тула · диагностический лист",attribution="Synthetic test, not geographic data",
                legend=[dict(title="Проверочный слой "+str(i),color=[.25,.4,.7,1]) for i in range(32)])
            p=s.plan(request);a,b,c,d=p["tile_range"]
            # Dark map makes any white strip seams visibly measurable.
            tile=Image.new("RGBA",(256,256),(30,70,95,255))
            dr=ImageDraw.Draw(tile);dr.line((0,0,255,255),fill=(160,90,35,255),width=4)
            # Exercise the actual production single RGBA mosaic path for
            # both small and optional 100MP PDF. The separate parity test
            # above preserves independent legacy PNG-source comparison.
            strip=Image.new("RGBA",((c-a+1)*256,256))
            for x in range(a,c+1):strip.paste(tile,((x-a)*256,0))
            raster=strip.tobytes()
            with open("mosaic.rgba","wb") as spool:
                for _ in range(b,d+1):spool.write(raster)
            del strip,raster
            s.write_sheet(p,{**request,"output_format":"pdf","legend_page":True})
            with open("sheet.pdf","rb") as f:assert f.read(5)==b"%PDF-"
            info=command("pdfinfo","sheet.pdf")
            assert re.search(r"Pages:\s+2\b",info)
            dims=re.search(r"Page size:\s+([0-9.]+) x ([0-9.]+) pts",info)
            assert dims and all(abs(float(v)-72*n/p["dpi"])<.02 for v in dims.groups())
            text=command("pdftotext","-layout","sheet.pdf","-")
            assert "Тула" in text and p["crs"] in text and "Слои карты" in text and "Проверочный слой 31" in text
            listing=command("pdfimages","-list","sheet.pdf").splitlines()[2:]
            _,_,mw,mh=p["map_rect"];rows=[x.split() for x in listing if x.strip()]
            assert rows and all(int(r[0])==1 and int(r[3])==mw and int(r[4])<=134 for r in rows),rows
            assert len(rows)==len(range(0,mh,128))
            # Extract lossless image streams and compare to actual warped TIFF
            # pixels, proving every source row present and no baked collar.
            subprocess.run(["pdfimages","-png","sheet.pdf","native"],check=True)
            ds=gdal.Open("map.tif")
            for i,start in enumerate(range(0,mh,128)):
                y=max(0,start-3);sh=min(mh,start+128+3)-y
                raw=ds.ReadRaster(0,y,mw,sh,buf_type=gdal.GDT_Byte,band_list=[1,2,3,4],buf_pixel_space=4,buf_line_space=4*mw,buf_band_space=1)
                rgba=Image.frombytes("RGBA",(mw,sh),bytes(raw));expect=Image.new("RGB",(mw,sh),"white");expect.paste(rgba,(0,0),rgba.getchannel("A"))
                with Image.open(f"native-{i:03}.png") as actual:
                    assert actual.size==(mw,sh) and ImageChops.difference(expect,actual.convert("RGB")).getbbox() is None
            if n==2000:
                subprocess.run(["pdftoppm","-f","1","-l","1","-r",str(p["dpi"]),"-png","sheet.pdf","proof"],check=True)
                with Image.open("proof-1.png") as im:
                    assert im.size==(n,n)
                    mx,my,mw,mh=p["map_rect"]
                    for y in range(my+128,my+mh,128):
                        # Any long white strip seam would violate this.
                        px=im.crop((mx+20,y,mx+mw-20,y+1)).convert("RGB")
                        assert sum(min(c)>240 for c in px.getdata())<mw*.05
            print(f"PASS {n}px hybrid PDF, {len(rows)} exact strips, 2 pages, {72*n/p['dpi']:.2f}pt",flush=True)
        finally:os.chdir(prior)
png_filter0_parity()
native_mosaic_parity()
verify(2000)
if os.getenv("SHEET_PDF_LARGE")=="1":verify(10000)
