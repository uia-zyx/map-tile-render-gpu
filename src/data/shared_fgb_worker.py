"""Bounded read-only FlatGeobuf window. No driver autoselection, URL or sidecar."""
import resource
resource.setrlimit(resource.RLIMIT_AS, (768 * 1024**2, 768 * 1024**2))
resource.setrlimit(resource.RLIMIT_CPU, (12, 12))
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

def query(layer, code, bounds):
    assert len(bounds) == 4 and all(math.isfinite(v) for v in bounds)
    x0,y0,x1,y1=bounds
    assert -180 <= x0 < x1 <= 180 and -90 <= y0 < y1 <= 90
    conversion = None
    if code == 3857:
        forward = osr.CoordinateTransformation(reference(4326), reference(3857))
        x0,y0,_=forward.TransformPoint(x0,max(-89.999999,y0)); x1,y1,_=forward.TransformPoint(x1,min(89.999999,y1))
        conversion = osr.CoordinateTransformation(reference(3857), reference(4326))
    layer.SetSpatialFilterRect(x0,y0,x1,y1)
    rows=[]; size=0
    definition=layer.GetLayerDefn()
    bool_fields=[definition.GetFieldDefn(i).GetName() for i in range(definition.GetFieldCount()) if definition.GetFieldDefn(i).GetSubType()==ogr.OFSTBoolean]
    for feature in layer:
        if len(rows) >= MAX_ROWS: raise Budget()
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
        if len(props.encode()) > 65536 or len(wkb)>MAX_WIRE: raise Budget()
        row=[identity,wkb.hex(),props]
        size += len(json.dumps(row,ensure_ascii=False,separators=(',',':')).encode())+1
        if size > MAX_WIRE-1024: raise Budget()
        rows.append(row)
    print(json.dumps({'ok':True,'rows':rows},ensure_ascii=False,separators=(',',':')))

try:
    mode, path, *args = sys.argv[1:]
    ds, layer, code = open_source(path)
    if mode == 'probe': assert not args
    else:
        assert mode == 'query' and len(args)==4
        query(layer,code,[float(v) for v in args])
except Budget:
    print('{"ok":false,"code":"budget"}'); sys.exit(0)
except Exception:
    sys.exit(1)
