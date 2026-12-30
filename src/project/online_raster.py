"""Read only a known Natural Earth TIFF from a SHA-256 verified ZIP.

The caller supplies neither URLs nor filesystem paths from the request. Never
extract archive paths: copy exactly one identified member into a fixed private
filename, and ignore all publisher documentation and world-file sidecars.
"""
import math
import os
import stat
import sys
import zipfile

from osgeo import gdal

gdal.UseExceptions()
archive, member, output = sys.argv[1:]
if member not in ('SR_50M.tif', 'GRAY_50M_SR_W.tif'):
    raise ValueError('unsupported raster member')
stem = member[:-4]
expected = {member, stem + '.prj', stem + '.tfw', stem + '.README.html', stem + '.VERSION.txt'}
source = os.path.join(os.path.dirname(output), 'source.tif')
MAX_INPUT = 16 * 1024 * 1024
MAX_TIFF = 60 * 1024 * 1024
MAX_EXPANDED = 64 * 1024 * 1024
if not 0 < os.path.getsize(archive) <= MAX_INPUT:
    raise ValueError('archive exceeds limit')
with zipfile.ZipFile(archive) as z:
    entries = z.infolist()
    if len(entries) != len(expected) or {i.filename for i in entries} != expected:
        raise ValueError('unexpected or duplicate archive members')
    if sum(i.file_size for i in entries) > MAX_EXPANDED:
        raise ValueError('archive expansion exceeds limit')
    for info in entries:
        mode = stat.S_IFMT(info.external_attr >> 16)
        if info.is_dir() or mode not in (0, stat.S_IFREG) or info.flag_bits & 1:
            raise ValueError('archive entry is not a plain unencrypted file')
        if info.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED):
            raise ValueError('unexpected compression method')
        if info.file_size < 0 or info.compress_size > MAX_INPUT:
            raise ValueError('archive entry size invalid')
    info = z.getinfo(member)
    if not 0 < info.file_size <= MAX_TIFF:
        raise ValueError('TIFF expansion exceeds limit')
    count = 0
    with z.open(info, 'r') as src, open(source, 'xb') as dst:
        while chunk := src.read(1024 * 1024):
            count += len(chunk)
            if count > MAX_TIFF or count > info.file_size:
                raise ValueError('TIFF expansion exceeds limit')
            dst.write(chunk)
    if count != info.file_size:
        raise ValueError('truncated archive member')

# The two admitted, verified releases embed their own WGS84 GeoTIFF metadata.
# No TFW/PRJ is read or guessed. Refuse changes to geographic semantics.
ds = gdal.OpenEx(source, gdal.OF_RASTER | gdal.OF_READONLY, allowed_drivers=['GTiff'])
if ds is None or ds.RasterXSize != 10800 or ds.RasterYSize != 5400 or ds.RasterCount != 1:
    raise ValueError('unexpected source raster dimensions')
band = ds.GetRasterBand(1)
if band.DataType != gdal.GDT_Byte or band.GetColorInterpretation() != gdal.GCI_GrayIndex:
    raise ValueError('unexpected source raster type')
srs = ds.GetSpatialRef()
if srs is None or not srs.IsGeographic() or srs.GetAuthorityCode(None) != '4326':
    raise ValueError('source is not WGS84')
actual = ds.GetGeoTransform(can_return_null=True)
expected_transform = (-180.0, 360.0 / 10800, 0.0, 90.0, 0.0, -180.0 / 5400)
if actual is None or any(not math.isclose(a, b, rel_tol=0.0, abs_tol=1e-8) for a, b in zip(actual, expected_transform)):
    raise ValueError('unexpected source geotransform')

# Native project limit is 16.7 million pixels. Explicitly create bounded
# overview imagery, not the original full-resolution (58 million pixel) map.
out = gdal.Translate(
    output, ds, format='GTiff', width=4096, height=2048, resampleAlg='average',
    creationOptions=['TILED=YES', 'COMPRESS=DEFLATE', 'PREDICTOR=2', 'NUM_THREADS=1'],
)
if out is None or out.RasterXSize != 4096 or out.RasterYSize != 2048:
    raise ValueError('overview conversion failed')
out.FlushCache()
out = None
ds = None
if not 0 < os.path.getsize(output) <= 32 * 1024 * 1024:
    raise ValueError('output exceeds native image upload limit')
