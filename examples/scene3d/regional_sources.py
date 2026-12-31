"""Bounded source acquisition for the isolated 3D demo. No DB or server credentials."""
from __future__ import annotations

import hashlib
import json
import math
from pathlib import Path
import struct
import tempfile
import time
import urllib.request
import urllib.parse
import zlib

PBF_URL = 'https://download.geofabrik.de/europe/monaco/monaco-261230.osm.pbf'
PBF_SHA = '9f15a769c9d95ca453044715339aa6b60498ac6715c2df13e8f0036840b47249'
DEM_ROOT = 'https://copernicus-dem-30m.s3.amazonaws.com/'
MONACO_DEM_SHA = '234bb778988bde3a554a45184b8328e67accd8187d2b8745a4c456d41edd6466'
LICENSE = 'https://documentation.dataspace.copernicus.eu/APIs/SentinelHub/Data/DEM/resources/license/License-COPDEM-30.pdf'
PBF_CAP = 128 * 1024**2
DEM_TILE_CAP = 64 * 1024**2
DEM_TILE_MAX = 16
DEM_TOTAL_CAP = 512 * 1024**2


def sha(path: Path) -> str:
    h = hashlib.sha256()
    with path.open('rb') as f:
        for chunk in iter(lambda: f.read(1024**2), b''): h.update(chunk)
    return h.hexdigest()


def atomic_json(path: Path, data):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False, mode='w', encoding='utf-8') as f:
        tmp = Path(f.name)
        try:
            json.dump(data, f, ensure_ascii=False, indent=2)
            f.close(); tmp.chmod(0o644); tmp.replace(path)
        except BaseException:
            tmp.unlink(missing_ok=True); raise


def pbf_url(url: str) -> str:
    parsed = urllib.parse.urlsplit(url)
    if (parsed.scheme != 'https' or parsed.netloc != 'download.geofabrik.de' or parsed.query or parsed.fragment
            or not parsed.path.endswith('.osm.pbf') or '%' in parsed.path or '..' in parsed.path.split('/')):
        raise ValueError('Only explicit public Geofabrik HTTPS .osm.pbf URLs are supported. Download other sources yourself and use --pbf.')
    return url


class SourceRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if req.full_url.startswith(DEM_ROOT):
            raise ValueError('DEM redirect refused')
        pbf_url(newurl)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def acquire(path: Path, *, url: str, expected: str | None, cap: int, local: Path | None, ledger: dict, key: str) -> dict:
    """Immutable content cache. Recorded SHA256 detects corrupt/replaced input; not signed publisher proof."""
    if expected and (len(expected) != 64 or any(c not in '0123456789abcdef' for c in expected)):
        raise ValueError('Expected SHA256 must be 64 lowercase hexadecimal characters')
    existing = ledger.get(key)
    if path.exists():
        actual = sha(path) if path.is_file() and 0 < path.stat().st_size <= cap else None
        if not actual or not existing or existing.get('sha256') != actual or (expected and expected != actual):
            raise ValueError(f'Existing source is unrecorded or mismatched; not overwritten: {path}. Choose a new --work directory.')
        if local and sha(local) != actual: raise ValueError('Requested local input differs from existing fixture; choose a new --work directory')
        if not local and url and existing.get('url') not in (url,None) and not expected:
            raise ValueError('Requested source URL differs from existing fixture; choose a new --work directory')
        return existing
    if local and (not local.is_file() or not 0 < local.stat().st_size <= cap):
        raise ValueError(f'Local input missing or over {cap} bytes: {local.name}')
    start = time.monotonic(); size = 0
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        temp = Path(tmp.name)
        try:
            if local:
                source = local.open('rb'); length = local.stat().st_size; etag = None
            else:
                if not url:raise ValueError('Cached local source missing; provide --pbf again')
                req = urllib.request.Request(url, headers={'User-Agent':'RustMap regional 3D example/1.0','Accept-Encoding':'identity'})
                source = urllib.request.build_opener(SourceRedirect()).open(req, timeout=30)
                length = int(source.headers.get('Content-Length','0')); etag = source.headers.get('ETag')
            with source:
                if not 0 < length <= cap: raise ValueError('Missing or excessive Content-Length')
                while chunk := source.read(1024**2):
                    size += len(chunk)
                    if size > cap or time.monotonic()-start > 180: raise ValueError('Source exceeds byte/time limit')
                    tmp.write(chunk)
                if size != length: raise ValueError('Incomplete source file')
            tmp.close(); actual = sha(temp)
            if expected and actual != expected: raise ValueError(f'Source checksum mismatch: {key}')
            temp.chmod(0o644); temp.replace(path)
            record = {'url':url if not local else None,'file':path.name,'bytes':size,'sha256':actual,
                      'checksum_basis':'expected SHA256 verified' if expected else 'SHA256 of acquired bytes; not publisher-signed', 'etag':etag}
            if local: record['source_file']=local.name
            ledger[key]=record
            return record
        except BaseException:
            temp.unlink(missing_ok=True); raise


def checked_bbox(values):
    if len(values) != 4: raise ValueError('Bounds must be west south east north')
    w,s,e,n = map(float,values)
    if not all(map(math.isfinite,(w,s,e,n))) or not (-180 <= w < e <= 180 and -85 <= s < n <= 85):
        raise ValueError('Bounds must be ordered WGS84 within Web Mercator; split antimeridian regions explicitly')
    return [w,s,e,n]


def bbox_intersection(a,b):
    return checked_bbox([max(a[0],b[0]),max(a[1],b[1]),min(a[2],b[2]),min(a[3],b[3])])


def varint(buf,i):
    n=0
    for shift in range(0,70,7):
        if i>=len(buf): raise ValueError('Truncated PBF protobuf')
        b=buf[i]; i+=1; n|=(b&127)<<shift
        if b<128:return n,i
    raise ValueError('Oversized PBF varint')


def fields(buf):
    i=0
    while i<len(buf):
        key,i=varint(buf,i); n=key>>3; wire=key&7
        if not n: raise ValueError('Invalid PBF field')
        if wire==0:v,i=varint(buf,i)
        elif wire==2:
            length,i=varint(buf,i)
            if length>len(buf)-i:raise ValueError('Truncated PBF field')
            v=buf[i:i+length];i+=length
        elif wire in (1,5):
            length=8 if wire==1 else 4
            if i+length>len(buf):raise ValueError('Truncated PBF field')
            v=buf[i:i+length];i+=length
        else:raise ValueError('Unsupported PBF protobuf wire type')
        yield n,v


def pbf_header_bounds(path:Path):
    """Read only bounded OSMHeader. Historical/change PBF is not accepted."""
    with path.open('rb') as f:
        size_bytes=f.read(4)
        if len(size_bytes)!=4: raise ValueError('Invalid OSM PBF')
        size=struct.unpack('>I',size_bytes)[0]
        if not 0<size<=64*1024: raise ValueError('Invalid OSM PBF header length')
        raw=f.read(size)
        if len(raw)!=size:raise ValueError('Truncated OSM blob header')
        header=dict(fields(raw)); length=header.get(3,0)
        if header.get(1)!=b'OSMHeader' or not isinstance(length,int) or not 0<length<=1024**2:
            raise ValueError('Full current OSM PBF with OSMHeader required')
        raw=f.read(length)
        if len(raw)!=length:raise ValueError('Truncated OSM header blob')
    blob=dict(fields(raw))
    if isinstance(blob.get(1),bytes): decoded=blob[1]
    elif isinstance(blob.get(3),bytes) and isinstance(blob.get(2),int) and 0<blob[2]<=1024**2:
        decomp=zlib.decompressobj();decoded=decomp.decompress(blob[3],blob[2]+1)
        if len(decoded)!=blob[2] or not decomp.eof:raise ValueError('Invalid compressed OSM header')
    else: raise ValueError('Unsupported OSM header compression')
    header=list(fields(decoded)); required=[v for n,v in header if n==4]
    if b'OsmSchema-V0.6' not in required or any(v not in (b'OsmSchema-V0.6',b'DenseNodes') for v in required):
        raise ValueError('Unsupported/historical OSM PBF required features')
    bounds=[v for n,v in header if n==1]
    if not bounds:return None
    if len(bounds)!=1:raise ValueError('Ambiguous OSM header extent')
    v=dict(fields(bounds[0])); decode=lambda n: ((n>>1)^-(n&1))/1e9
    return checked_bbox([decode(v[i]) for i in (1,4,2,3)])


def dem_tiles(bbox):
    w,s,e,n=checked_bbox(bbox)
    out=[]
    # Count before enumeration; a global input is rejected without network.
    count=(math.ceil(n)-math.floor(s))*(math.ceil(e)-math.floor(w))
    if not 0<count<=DEM_TILE_MAX:raise ValueError(f'Selected region requires {count} DEM tiles; limit is {DEM_TILE_MAX}. Select a smaller --bbox within the PBF extent.')
    for lat in range(math.floor(s),math.ceil(n)):
        for lon in range(math.floor(w),math.ceil(e)):
            key=f"Copernicus_DSM_COG_10_{'N' if lat>=0 else 'S'}{abs(lat):02d}_00_{'E' if lon>=0 else 'W'}{abs(lon):03d}_00_DEM"
            out.append((lat,lon,key))
    return out


def validate_dem_tile(gdal,path,lat,lon):
    ds=gdal.OpenEx(str(path),gdal.OF_RASTER|gdal.OF_READONLY,allowed_drivers=['GTiff'])
    if ds is None or ds.RasterCount!=1 or not 0<ds.RasterXSize*ds.RasterYSize<=20_000_000:raise ValueError('Expected bounded one-band physical DEM GeoTIFF')
    srs=ds.GetSpatialRef();gt=ds.GetGeoTransform(can_return_null=True)
    if not srs or srs.GetAuthorityCode(None)!='4326' or not gt or gt[1]<=0 or gt[5]>=0 or gt[2] or gt[4]:raise ValueError('Expected Copernicus WGS84 north-up tile')
    observed=[gt[0],gt[3]+ds.RasterYSize*gt[5],gt[0]+ds.RasterXSize*gt[1],gt[3]]
    if any(abs(a-b)>0.003 for a,b in zip(observed,(lon,lat,lon+1,lat+1))):raise ValueError('DEM tile does not match selected geographic cell')
    kind=ds.GetRasterBand(1).DataType
    if kind not in (gdal.GDT_Float32,gdal.GDT_Float64,gdal.GDT_Int16,gdal.GDT_Int32):raise ValueError('DEM must be signed/numeric heights, not imagery')
    ds=None


def building_part_osm_config(stock: str) -> str:
    """Preserve GDAL default OSM config; classify *closed* building:part ways
    as polygons in this isolated import only. GDAL still respects area=no."""
    import re
    pattern=r'(?m)^closed_ways_are_polygons=([^\r\n]+)$'
    matches=list(re.finditer(pattern,stock))
    if len(matches)!=1:raise ValueError('Expected exactly one GDAL closed-way polygon configuration')
    line=matches[0];keys=line.group(1).split(',')
    if 'building:part' not in keys:keys.append('building:part')
    return stock[:line.start()]+('closed_ways_are_polygons='+','.join(keys))+stock[line.end():]
