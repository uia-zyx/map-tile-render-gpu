"""Embedded, read-only GeoPackage subset catalog. Input is a server temp file."""
import json
import pathlib
import re
import sqlite3
import sys
import unicodedata

# No network, extensions, writes, caller SQL, or registered external geometry/SQL
# functions. Python isolated mode is used by the caller.
path = pathlib.Path(sys.argv[1]).resolve()
db = sqlite3.connect(path.as_uri() + '?mode=ro&immutable=1', uri=True)
db.enable_load_extension(False)
db.execute('PRAGMA trusted_schema=OFF')
db.execute('PRAGMA query_only=ON')
db.setlimit(sqlite3.SQLITE_LIMIT_ATTACHED, 0)
db.setlimit(sqlite3.SQLITE_LIMIT_LENGTH, 2 * 1024 * 1024)
db.setlimit(sqlite3.SQLITE_LIMIT_COLUMN, 512)
assert db.execute('PRAGMA application_id').fetchone()[0] == 0x47504b47

# table_list distinguishes real tables from views, virtual modules and their
# shadow tables. GPKG's standard RTree is the sole supported virtual module.
schema = db.execute('PRAGMA table_list').fetchall()
assert len(schema) <= 1024
kinds = {name: kind for ns, name, kind, *_ in schema if ns == 'main'}
assert 'view' not in kinds.values()
# Stored/virtual generated columns can evaluate SQL functions on reads. The
# import subset accepts plain physical tables and standard rtree shadows only.
for name, kind in kinds.items():
    if kind == 'table':
        assert all(hidden == 0 for (hidden,) in db.execute('SELECT hidden FROM pragma_table_xinfo(?)', (name,)))
for name in ('gpkg_contents', 'gpkg_geometry_columns', 'gpkg_spatial_ref_sys'):
    assert kinds.get(name) == 'table'
if 'gpkg_extensions' in kinds:
    assert kinds['gpkg_extensions'] == 'table'
    extensions = db.execute('SELECT DISTINCT extension_name FROM gpkg_extensions LIMIT 33').fetchall()
    assert len(extensions) <= 32
    assert all(name in {'gpkg_rtree_index', 'gpkg_crs_wkt', 'gpkg_metadata', 'gpkg_schema'}
               for (name,) in extensions)
# No external XML entity or doctype in optional standard metadata. Do not copy
# metadata XML to the normalized GeoJSON; GDAL is also configured -nomd.
if 'gpkg_metadata' in kinds:
    assert kinds['gpkg_metadata'] == 'table'
    for md, in db.execute('SELECT metadata FROM gpkg_metadata'):
        assert isinstance(md, str) and '<!DOCTYPE' not in md.upper() and '<!ENTITY' not in md.upper() and 'HTTP://WWW.W3.ORG/2001/XINCLUDE' not in md.upper()

# All input layers must be named physical tables. Only simple non-curved vector
# geometry with an explicitly declared positive EPSG CRS is offered.
rows = db.execute('''
    SELECT c.table_name, g.column_name, g.geometry_type_name,
           c.srs_id, g.srs_id, s.organization, s.organization_coordsys_id
    FROM gpkg_contents c JOIN gpkg_geometry_columns g ON c.table_name=g.table_name
    LEFT JOIN gpkg_spatial_ref_sys s ON g.srs_id=s.srs_id
    WHERE c.data_type='features' ORDER BY c.table_name LIMIT 65
''').fetchall()
assert 0 < len(rows) <= 64
assert db.execute("SELECT COUNT(*) FROM gpkg_contents WHERE data_type='features'").fetchone()[0] == len(rows)
assert len({r[0] for r in rows}) == len(rows)
expected_rtrees = set()
layers = []
for name, geom, kind, contents_srs, geom_srs, org, epsg in rows:
    assert isinstance(name, str) and kinds.get(name) == 'table'
    assert isinstance(geom, str) and geom
    assert geom in {column for (column,) in db.execute('SELECT name FROM pragma_table_xinfo(?) WHERE hidden=0', (name,))}
    expected_rtrees.add('rtree_' + name + '_' + geom)
    safe_name = (0 < len(name.encode('utf-8')) <= 200 and not name.startswith(('-', '@'))
                 and not name.lower().startswith(('gpkg_', 'sqlite_', 'rtree_'))
                 and not any(unicodedata.category(ch) in {'Cc','Cf'} or ch in '/\\:' for ch in name))
    if (safe_name and kind in {'GEOMETRY', 'POINT', 'MULTIPOINT', 'LINESTRING',
                               'MULTILINESTRING', 'POLYGON', 'MULTIPOLYGON', 'GEOMETRYCOLLECTION'}
        and contents_srs == geom_srs and type(epsg) is int and 0 < epsg <= 999999
        and isinstance(org, str) and org.upper() == 'EPSG' and type(geom_srs) is int and geom_srs > 0):
        # Physical schema only, no row scan. GeoPackage's INTEGER primary key
        # is the OGR feature identifier, not an ordinary property.
        fields = []
        for field_name, native, notnull, pk in db.execute(
            'SELECT name,type,"notnull",pk FROM pragma_table_info(?) ORDER BY cid', (name,)):
            if field_name == geom or (pk and native.upper() == "INTEGER"):
                continue
            assert isinstance(field_name, str) and 0 < len(field_name.encode("utf-8")) <= 200
            assert not any(unicodedata.category(ch) in {"Cc", "Cf"} for ch in field_name)
            assert isinstance(native, str) and len(native) <= 128
            base = native.upper().split("(")[0].strip()
            field_kind = ("boolean" if base == "BOOLEAN" else
                          "integer" if base in {"TINYINT", "SMALLINT", "MEDIUMINT", "INT", "INTEGER", "BIGINT"} else
                          "number" if base in {"FLOAT", "DOUBLE", "REAL"} else
                          "text" if base == "TEXT" else "unsupported")
            fields.append({"name": field_name, "kind": field_kind, "native_type": native,
                           "nullable": not bool(notnull)})
        assert len(fields) <= 256
        layers.append({'name': name, 'geometry_type': kind, 'source_epsg': epsg, 'fields': fields})

# Require the exact built-in RTree grammar, with no arbitrary virtual module
# options. This accommodates the standard GDAL quoted-name declaration.
for name, sql in db.execute("SELECT name,sql FROM sqlite_schema WHERE type='table'"):
    if kinds.get(name) != 'virtual':
        continue
    assert name in expected_rtrees and isinstance(sql, str)
    quoted = re.escape('"' + name.replace('"', '""') + '"')
    bare = re.escape(name)
    assert re.fullmatch(r'CREATE\s+VIRTUAL\s+TABLE\s+(?:'+quoted+'|'+bare+
                        r')\s+USING\s+rtree\s*\(\s*id\s*,\s*minx\s*,\s*maxx\s*,\s*miny\s*,\s*maxy\s*\)\s*;?',
                        sql, re.IGNORECASE | re.ASCII)
# WKT is read by the native driver even though conversion uses the declared
# EPSG authority. Reject explicit file/pipeline/grid references in all stored
# definitions rather than permitting user-controlled PROJ operations.
srs_columns = {name for (name,) in db.execute("SELECT name FROM pragma_table_info('gpkg_spatial_ref_sys')")}
for column in ('definition', 'definition_12_063'):
    if column not in srs_columns:
        continue
    sql = ('SELECT definition FROM gpkg_spatial_ref_sys' if column == 'definition' else
           'SELECT definition_12_063 FROM gpkg_spatial_ref_sys')
    for (definition,) in db.execute(sql):
        if definition is None:
            continue
        assert isinstance(definition, str)
        low = definition.lower()
        assert not re.search(r'parameterfile\s*[\[(]', low)
        assert '+geoidgrids=' not in low and '+grids=' not in low and '+init=' not in low
        assert '+proj=pipeline' not in low
        assert all(grid == '@null' for grid in re.findall(r'\+nadgrids=([^\s"\]]+)', low))
assert layers
print(json.dumps({'layers': layers, 'unsupported_layers': len(rows)-len(layers)}, ensure_ascii=False))
