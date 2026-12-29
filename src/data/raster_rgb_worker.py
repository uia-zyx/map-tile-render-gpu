"""Bounded isolated GDAL RGB worker; no dataset is retained across requests."""
import os
import json
import resource
import select
import struct
import sys

# Unsupported driver/version/shape is distinguishable from a failed warp.
UNSUPPORTED = 42
FAILED = 43
MAX_BYTES = 32 * 1024 * 1024

def initialize():
    # Keep the optional helper isolated and bounded even on a malformed source.
    # Do not change the renderer's OS or linked GDAL ABI: the distro binding
    # is compiled against its own installed libGDAL (including Bookworm 3.6.2).
    for key, maximum in ((resource.RLIMIT_AS, 768*1024*1024),
                         (resource.RLIMIT_FSIZE, 256*1024*1024)):
        soft, hard = resource.getrlimit(key)
        limit = min(v for v in (soft,hard,maximum) if v != resource.RLIM_INFINITY)
        resource.setrlimit(key,(limit,limit))
    try:
        from osgeo import gdal
    except ImportError:
        return None
    if not 3060200 <= int(gdal.VersionInfo()) < 4000000:
        return None
    gdal.UseExceptions()
    gdal.SetCacheMax(64 * 1024 * 1024)
    gdal.SetConfigOption('GDAL_NUM_THREADS', '1')
    gdal.SetConfigOption('GDAL_PAM_ENABLED', 'NO')
    gdal.SetConfigOption('PROJ_NETWORK', 'OFF')
    return gdal

def stage(magic):
    sys.stdout.buffer.write(struct.pack('>4sII', magic, 0, 0))
    sys.stdout.buffer.flush()

def run_request(gdal,args):
    # Arguments are constructed only by the validated server, never a shell.
    if len(args) != 7:
        return FAILED
    path, *bounds, size, raw = args
    size = int(size)
    bounds = [float(v) for v in bounds]
    if not 1 <= size <= 2048 or raw not in ('0','1'):
        return FAILED
    if not os.path.isfile(path) or not path.lower().endswith(('.tif','.tiff')) or path.startswith('/vsi') or '://' in path:
        return UNSUPPORTED
    driver=gdal.IdentifyDriverEx(path,gdal.OF_RASTER,allowed_drivers=['GTiff'])
    if driver is None or driver.ShortName!='GTiff':
        return UNSUPPORTED
    # A recognized GTiff that cannot be opened is a real processing failure,
    # not a reason to run a second warp through the legacy CLI.
    dataset = gdal.OpenEx(path, gdal.OF_RASTER | gdal.OF_READONLY, allowed_drivers=['GTiff'])
    if dataset is None or dataset.GetDriver().ShortName != 'GTiff':
        return FAILED
    interpretations = [gdal.GCI_RedBand, gdal.GCI_GreenBand, gdal.GCI_BlueBand]
    if dataset.RasterCount == 4:
        interpretations.append(gdal.GCI_AlphaBand)
    if dataset.RasterCount != len(interpretations) or not dataset.GetProjectionRef():
        return UNSUPPORTED
    for i, interpretation in enumerate(interpretations,1):
        band = dataset.GetRasterBand(i)
        if band.DataType != gdal.GDT_Byte or band.GetColorInterpretation() != interpretation:
            return UNSUPPORTED
    # Preserve the exact old GTiff driver stage, including color profile,
    # alpha and mask semantics, without physical temporary scanline I/O.
    warp_path = '/vsimem/rustmap-warp.tif'
    png_path = '/vsimem/rustmap-tile.png'
    try:
        stage(b'RGGO')
        result = gdal.Warp(warp_path, dataset, format='GTiff', dstSRS='EPSG:3857',
                           outputBounds=bounds, width=size, height=size,
                           resampleAlg='bilinear', warpMemoryLimit=64, dstAlpha=True)
        if result is None:
            return FAILED
        result = None # flush GeoTIFF completely before translating
        dataset = None
        stage(b'RGPN')
        result = gdal.Translate(png_path, warp_path, format='PNG')
        if result is None:
            return FAILED
        result = None
        png_size = gdal.VSIStatL(png_path).size
        raw_size = gdal.VSIStatL(warp_path).size if raw == '1' else 0
        if not 24 <= png_size <= MAX_BYTES:
            return FAILED
        if raw_size > MAX_BYTES:
            raw_size = 0 # previous raw cache also skips oversized TIFF
        out = sys.stdout.buffer
        out.write(struct.pack('>4sII', b'RGW1', raw_size, png_size))
        for name, length in ((warp_path,raw_size),(png_path,png_size)):
            if length:
                # Native GDAL owns allocation and binary TIFF/PNG encoding;
                # copy only the exact, bounded frame length to the pipe.
                handle = gdal.VSIFOpenL(name,'rb')
                if handle is None:
                    return FAILED
                try:
                    while length:
                        chunk = gdal.VSIFReadL(1, min(length,65536), handle)
                        if not chunk:
                            return FAILED
                        out.write(chunk)
                        length -= len(chunk)
                finally:
                    gdal.VSIFCloseL(handle)
        out.flush()
        return 0
    finally:
        for name in (warp_path,png_path,png_path+'.aux.xml'):
            if gdal.VSIStatL(name) is not None:gdal.Unlink(name)

if __name__ == '__main__':
    try:
        gdal=initialize()
        if gdal is None:
            sys.stdout.buffer.write(struct.pack('>4sII',b'UNSP',0,0));sys.stdout.buffer.flush();sys.exit(0)
        if len(sys.argv)==2 and sys.argv[1]=='--persistent':
            sys.stdout.buffer.write(struct.pack('>4sII',b'RGHI',int(gdal.VersionInfo()),0));sys.stdout.buffer.flush()
            # Requests are bounded one-at-a-time from the owning Rust checkout.
            for _ in range(64):
                # Idle child exits independently; owner has no timer/task per request.
                if not select.select([sys.stdin.buffer],[],[],30)[0]:sys.exit(0)
                line=sys.stdin.buffer.readline(65537)
                if not line:sys.exit(0)
                if len(line)>65536 or not line.endswith(b'\n'):sys.exit(FAILED)
                args=json.loads(line)
                if not isinstance(args,list) or not all(isinstance(v,str) for v in args):sys.exit(FAILED)
                code=run_request(gdal,args)
                if code==UNSUPPORTED:
                    sys.stdout.buffer.write(struct.pack('>4sII',b'UNSP',0,0));sys.stdout.buffer.flush()
                elif code!=0:sys.exit(code)
            sys.exit(0)
        sys.exit(run_request(gdal,sys.argv[1:]))
    except Exception:
        # Do not expose source paths, metadata or internal stack traces.
        sys.exit(FAILED)
