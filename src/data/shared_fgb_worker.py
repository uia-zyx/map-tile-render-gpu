"""Bounded read-only FlatGeobuf window. No driver autoselection, URL or sidecar."""
import resource
resource.setrlimit(resource.RLIMIT_AS, (768 * 1024**2, 768 * 1024**2))
resource.setrlimit(resource.RLIMIT_CPU, (12, 180))
import json, math, os, stat, sys
from osgeo import gdal, ogr, osr
gdal.UseExceptions()
MAX_ROWS = 20_000
MAX_WIRE = 32 * 1024**2

def reference(code):
    s = osr.SpatialReference()
    assert s.ImportFromEPSG(code) == 0
    s.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    return s

def open_source(path):
    assert os.path.isabs(path) and os.path.realpath(path) == path and stat.S_ISREG(os.lstat(path).st_mode)
    with open(path, 'rb') as f:
        assert f.read(8) == b'fgb\x03fgb\x01'
    ds = gdal.OpenEx(path, gdal.OF_VECTOR | gdal.OF_READONLY, allowed_drivers=['FlatGeobuf'], open_options=['VERIFY_BUFFERS=YES'])
    assert ds is not None and ds.GetDriver().ShortName == 'FlatGeobuf' and ds.GetLayerCount() == 1
    layer = ds.GetLayer(0)
    assert layer.TestCapability(ogr.OLCFastSpatialFilter) and layer.GetFeatureCount(0) > 0
    definition = layer.GetLayerDefn()
    assert definition.GetFieldCount() <= 256
    typ = layer.GetGeomType()
    assert typ in (ogr.wkbPoint, ogr.wkbMultiPoint, ogr.wkbLineString, ogr.wkbMultiLineString, ogr.wkbPolygon, ogr.wkbMultiPolygon)
    supplied = layer.GetSpatialRef()
    assert supplied is not None
    supplied = supplied.Clone()
    supplied.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    # Only authoritative supported CRSs; never use arbitrary supplied WKT to
    # construct a transformation or fetch projection grids.
    candidates = [code for code in (4326, 3857) if supplied.IsSame(reference(code))]
    assert len(candidates) == 1
    fields = [definition.GetFieldDefn(i) for i in range(definition.GetFieldCount())]
    assert all(f.GetType() in (ogr.OFTInteger, ogr.OFTInteger64, ogr.OFTReal, ogr.OFTString) for f in fields)
    names = [f.GetName() for f in fields]
    assert len(set(names)) == len(names) and all(0 < len(n.encode()) <= 200 and not any(ord(c)<32 for c in n) for n in names)
    return ds, layer, candidates[0]

class Budget(Exception): pass

def iter_rows(layer, code, bounds, row_limit):
    assert len(bounds) == 4 and all(math.isfinite(v) for v in bounds)
    x0,y0,x1,y1=bounds
    assert -180 <= x0 < x1 <= 180 and -90 <= y0 < y1 <= 90
    conversion = None
    if code == 3857:
        forward = osr.CoordinateTransformation(reference(4326), reference(3857))
        x0,y0,_=forward.TransformPoint(x0,max(-89.999999,y0)); x1,y1,_=forward.TransformPoint(x1,min(89.999999,y1))
        conversion = osr.CoordinateTransformation(reference(3857), reference(4326))
    layer.SetSpatialFilterRect(x0,y0,x1,y1)
    definition=layer.GetLayerDefn()
    bool_fields=[definition.GetFieldDefn(i).GetName() for i in range(definition.GetFieldCount()) if definition.GetFieldDefn(i).GetSubType()==ogr.OFSTBoolean]
    for feature in layer:
        g=feature.GetGeometryRef()
        assert g is not None and not g.IsEmpty() and not g.Is3D() and not g.IsMeasured()
        if conversion:
            g=g.Clone(); assert g.Transform(conversion)==0
        wkb=bytes(g.ExportToWkb())
        values=feature.items()
        for name in bool_fields:
            if values[name] is not None: values[name]=bool(values[name])
        props=json.dumps(values,ensure_ascii=False,allow_nan=False,separators=(',',':'))
        identity=str(feature.GetFID())
        assert feature.GetFID() >= 0
        if len(props.encode()) > 65536 or len(wkb) > row_limit: raise Budget()
        row=[identity,wkb.hex(),props]
        yield row

def query(layer, code, bounds):
    rows=[]; size=0
    for row in iter_rows(layer, code, bounds, MAX_WIRE):
        if len(rows) >= MAX_ROWS: raise Budget()
        size += len(json.dumps(row,ensure_ascii=False,separators=(',',':')).encode())+1
        if size > MAX_WIRE-1024: raise Budget()
        rows.append(row)
    return rows

def stream_window(path, bounds, row_limit):
    assert isinstance(row_limit, int) and 256 <= row_limit <= MAX_WIRE
    ds, layer, code = open_source(path)
    count=0
    for row in iter_rows(layer, code, bounds, row_limit):
        line=json.dumps({'row':row},ensure_ascii=False,separators=(',',':'))
        if len(line.encode()) > row_limit: raise Budget()
        print(line)
        count += 1
    # A complete end receipt is required. EOF or an error after any row
    # invalidates the entire window; there is never a truncated success.
    print(json.dumps({'ok':True,'count':count,'retire':True},separators=(',',':')),flush=True)

def run_window(path, bounds):
    # Every request opens a fresh dataset. No mutable layer, transform, or
    # cached handle from another project or file revision survives this call.
    ds, layer, code = open_source(path)
    return query(layer, code, bounds)

def serve():
    for index in range(32):
        line = sys.stdin.buffer.readline(16385)
        if not line:
            return
        assert len(line) <= 16384 and line.endswith(b'\n')
        request = json.loads(line)
        stream = 'stream_max' in request
        assert set(request) == ({'path','bbox','stream_max'} if stream else {'path','bbox'})
        used = resource.getrusage(resource.RUSAGE_SELF)
        # Re-arm the per-window CPU allowance. RLIMIT_CPU is cumulative;
        # without this a cheap earlier request would shorten a later one.
        resource.setrlimit(resource.RLIMIT_CPU, (math.ceil(used.ru_utime + used.ru_stime) + (120 if stream else 12), 180))
        if stream:
            stream_window(request['path'], request['bbox'], request['stream_max'])
            return
        rows = run_window(request['path'], request['bbox'])
        usage = resource.getrusage(resource.RUSAGE_SELF)
        # CPU limit applies to the whole process, not individual requests.
        # Retire before reaching it on a later request. The hard limit and
        # parent wall-clock timeout still protect an expensive window.
        retire = index == 31 or usage.ru_utime + usage.ru_stime >= 24
        print(json.dumps({'ok':True,'rows':rows,'retire':retire},ensure_ascii=False,separators=(',',':')), flush=True)
        if retire:
            return

try:
    mode, *args = sys.argv[1:]
    if mode == 'probe':
        assert len(args) == 1
        ds, layer, code = open_source(args[0])
    else:
        assert mode == 'serve' and not args
        serve()
except Budget:
    print('{"ok":false,"code":"budget"}', flush=True); sys.exit(0)
except Exception:
    sys.exit(1)
