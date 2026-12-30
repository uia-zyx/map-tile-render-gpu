"""Read-only, bounded OGR discovery for non-SQLite vector uploads.

Only a private, caller-owned directory and explicit local driver are accepted.
No user-specified GDAL options, network URLs, or external VRT/SQL definitions.
"""
import json
import pathlib
import re
import stat
import sys
import unicodedata
import zipfile

from osgeo import gdal, ogr, osr

gdal.UseExceptions()
MAX_BYTES = 32 * 1024 * 1024
MAX_LAYERS = 64
MAX_FIELDS = 256
SIDECARS = {".shp", ".shx", ".dbf", ".prj", ".cpg"}
REQUIRED = {".shp", ".shx", ".dbf", ".prj"}


def safe_name(name):
    return (isinstance(name, str) and 0 < len(name.encode("utf-8")) <= 200
            and not name.startswith((".", "-", "@"))
            and not any(unicodedata.category(c) in {"Cc", "Cf"} or c in "/\\:" for c in name))


def check_wkt(raw):
    assert 0 < len(raw) <= 64 * 1024, "invalid projection definition size"
    low = raw.decode("utf-8-sig").lower()
    assert not re.search(r"parameterfile\s*[\[(]", low), "external CRS definition"
    assert not any(token in low for token in ("+geoidgrids=", "+grids=", "+init=", "+proj=pipeline")), "external CRS definition"
    assert all(grid == "@null" for grid in re.findall(r'\+nadgrids=([^\s"\]]+)', low)), "external CRS grids"


def extract_shapefiles(path, root):
    """No extractall, directories, symlinks, case aliases, encrypted entries,
    external links or auxiliary sidecars. Store only fixed generated filenames.
    Aggregate decompression size is preflighted and checked during reads."""
    root.mkdir(mode=0o700)
    groups = {}
    seen = set()
    with zipfile.ZipFile(path, "r") as archive:
        items = archive.infolist()
        assert 4 <= len(items) <= MAX_LAYERS * len(SIDECARS), "invalid ZIP member count"
        total = 0
        for item in items:
            original = item.orig_filename
            p = pathlib.PurePosixPath(original)
            assert safe_name(original) and p.name == original, "invalid ZIP member name"
            mode = (item.external_attr >> 16) & 0xFFFF
            assert not item.is_dir() and stat.S_IFMT(mode) in {0, stat.S_IFREG}, "nonphysical ZIP member"
            assert not item.flag_bits & 1 and item.compress_type in {zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED}, "unsupported ZIP member"
            key = original.casefold()
            assert key not in seen, "duplicate ZIP member"
            seen.add(key)
            suffix = p.suffix.lower()
            assert suffix in SIDECARS and safe_name(p.stem), "unsupported shapefile sidecar"
            total += item.file_size
            assert 0 < item.file_size <= MAX_BYTES and total <= MAX_BYTES, "ZIP decompression budget"
            group = groups.setdefault(p.stem.casefold(), {"name": p.stem, "items": {}})
            assert group["name"] == p.stem and suffix not in group["items"], "ambiguous shapefile stem"
            group["items"][suffix] = item
        assert 0 < len(groups) <= MAX_LAYERS, "invalid layer count"
        result = []
        for i, group in enumerate(sorted(groups.values(), key=lambda v: v["name"])):
            assert REQUIRED <= group["items"].keys(), "shapefile requires .shp, .shx, .dbf and .prj"
            stem = "layer_%03d" % i
            for suffix, item in group["items"].items():
                with archive.open(item, "r") as stream:
                    raw = stream.read(item.file_size + 1)
                assert len(raw) == item.file_size, "invalid ZIP entry size"
                if suffix in (".shp", ".shx"):
                    assert len(raw) >= 100 and raw[:4] == b"\x00\x00\x27\x0a", "invalid shapefile header"
                if suffix == ".prj":
                    check_wkt(raw)
                if suffix == ".cpg":
                    assert len(raw) <= 64 and re.fullmatch(rb"[A-Za-z0-9_\- .\r\n]+", raw), "invalid encoding sidecar"
                target = root / (stem + suffix)
                with target.open("xb") as out:
                    out.write(raw)
                target.chmod(0o400)
            result.append((group["name"], root / (stem + ".shp")))
    return result


def spatial_contract(layer):
    ref = layer.GetSpatialRef()
    assert ref is not None, "missing source CRS"
    ref = ref.Clone()
    check_wkt(ref.ExportToWkt().encode("utf-8"))
    ref.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    # Recognition of an existing EPSG definition only, not a guessed CRS.
    # AutoIdentifyEPSG can legitimately fail for unnamed custom WKT.
    try:
        ref.AutoIdentifyEPSG()
    except Exception:
        pass
    auth = ref.GetAuthorityName(None)
    code = ref.GetAuthorityCode(None)
    if auth != "EPSG" or not code:
        # ESRI .prj often loses the authority. Require a unique exact
        # authority match backed by PROJ; then verify IsSame.
        matches = [(s, c) for s, c in ref.FindMatches()
                   if c == 100 and s.GetAuthorityName(None) == "EPSG"]
        codes = {s.GetAuthorityCode(None) for s, _ in matches}
        assert len(codes) == 1, "source CRS requires explicit EPSG definition"
        code = codes.pop()
    assert code is not None and code.isdigit() and 0 < int(code) <= 999999, "invalid EPSG"
    expected = osr.SpatialReference()
    assert expected.ImportFromEPSG(int(code)) == 0, "unknown EPSG"
    expected.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    assert bool(ref.IsSame(expected)), "conflicting EPSG definition"
    return int(code)


def field_contract(layer):
    definition = layer.GetLayerDefn()
    assert definition.GetFieldCount() <= MAX_FIELDS, "field count exceeds budget"
    fields = []
    for i in range(definition.GetFieldCount()):
        f = definition.GetFieldDefn(i)
        name = f.GetName()
        assert safe_name(name), "unsupported field name"
        raw_type = f.GetType()
        subtype = f.GetSubType()
        if raw_type == ogr.OFTInteger and subtype == ogr.OFSTBoolean:
            kind = "boolean"
        elif raw_type in (ogr.OFTInteger, ogr.OFTInteger64):
            kind = "integer"
        elif raw_type == ogr.OFTReal:
            kind = "number"
        elif raw_type == ogr.OFTString:
            kind = "text"
        else:
            kind = "unsupported"
        fields.append({"name": name, "kind": kind, "native_type": f.GetTypeName(), "nullable": bool(f.IsNullable())})
    assert len({f["name"] for f in fields}) == len(fields), "ambiguous fields"
    return fields


def layer_contract(layer, name):
    assert safe_name(name), "invalid layer name"
    kind = layer.GetGeomType()
    assert not ogr.GT_HasZ(kind) and not ogr.GT_HasM(kind), "only declared 2D geometries are supported"
    names = {ogr.wkbPoint: "POINT", ogr.wkbMultiPoint: "MULTIPOINT",
             ogr.wkbLineString: "LINESTRING", ogr.wkbMultiLineString: "MULTILINESTRING",
             ogr.wkbPolygon: "POLYGON", ogr.wkbMultiPolygon: "MULTIPOLYGON"}
    assert kind in names, "unsupported geometry family"
    return {"name": name, "geometry_type": names[kind], "source_epsg": spatial_contract(layer),
            "fields": field_contract(layer)}


def discover(path, fmt):
    """Return pairs of public layer metadata, OGR dataset and actual layer.
    Dataset handles remain alive until conversion completes."""
    if fmt == "shapefile_zip":
        inputs = [(label, p, "ESRI Shapefile") for label, p in extract_shapefiles(path, path.parent / "shapes")]
        # Input is now only the verified generated sidecars, not an operator
        # directory listing. The Shapefile driver needs to find those sidecars.
        gdal.SetConfigOption("GDAL_DISABLE_READDIR_ON_OPEN", "TRUE")
        gdal.SetConfigOption("SHAPE_RESTORE_SHX", "NO")
    elif fmt == "flatgeobuf":
        with path.open("rb") as stream:
            assert stream.read(8) == b"fgb\x03fgb\x01", "invalid FlatGeobuf header"
        inputs = [(None, path, "FlatGeobuf")]
    else:
        raise ValueError("unsupported vector format")
    valid, unsupported = [], 0
    for name, file, driver in inputs:
        dataset = gdal.OpenEx(str(file), gdal.OF_VECTOR | gdal.OF_READONLY, allowed_drivers=[driver])
        assert dataset is not None and dataset.GetDriver().ShortName == driver, "wrong local vector driver"
        count = dataset.GetLayerCount()
        assert 1 <= count <= MAX_LAYERS and (name is None or count == 1), "invalid layer count"
        for idx in range(count):
            layer = dataset.GetLayerByIndex(idx)
            try:
                meta = layer_contract(layer, name if name is not None else layer.GetName())
            except (AssertionError, ValueError, RuntimeError):
                unsupported += 1
                continue
            valid.append((meta, dataset, layer))
    assert 0 < len(valid) <= MAX_LAYERS and len(valid) + unsupported <= MAX_LAYERS, "no eligible vector layers (CRS, geometry or schema)"
    assert len({meta["name"] for meta, _, _ in valid}) == len(valid), "ambiguous layer names"
    return valid, unsupported


def main():
    action, fmt, filename, *selection = sys.argv[1:]
    path = pathlib.Path(filename)
    assert path.is_file() and 0 < path.stat().st_size <= MAX_BYTES
    valid, unsupported = discover(path, fmt)
    if action == "inspect":
        assert not selection
        print(json.dumps({"layers": [meta for meta, _, _ in valid], "unsupported_layers": unsupported}, ensure_ascii=False))
        return
    assert action == "convert" and len(selection) == 1
    match = [(m, ds, layer) for m, ds, layer in valid if m["name"] == selection[0]]
    assert len(match) == 1, "select one eligible layer"
    meta, dataset, layer = match[0]
    assert all(f["kind"] != "unsupported" for f in meta["fields"]), "unsupported attribute type"
    # GDAL's RFC7946 output preserves ordinary scalar properties and performs
    # CRS transformation. The Rust caller validates the output again and
    # enforces the normalized bytes and geometry limits before persistence.
    options = gdal.VectorTranslateOptions(options=["-f", "GeoJSON", "-s_srs", "EPSG:%d" % meta["source_epsg"],
        "-t_srs", "EPSG:4326", "-lco", "RFC7946=YES", "-lco", "WRITE_BBOX=NO",
        "-nln", "data", "-limit", "100001", "-nomd", "-noNativeData", layer.GetName()])
    output = gdal.VectorTranslate("/vsistdout/", dataset, options=options)
    assert output is not None, "vector translation failed"
    output = None


if __name__ == "__main__":
    main()
