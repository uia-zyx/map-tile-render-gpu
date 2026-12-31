#!/usr/bin/env python3
"""Run with GDAL Python installed. Derive compact public OSM/DEM gallery fixture."""
from osgeo import ogr,gdal
from pathlib import Path
import json,re,hashlib,collections,subprocess,math
import argparse, tempfile, urllib.request

SCRIPT = Path(__file__).resolve().parent
PBF = ("https://download.geofabrik.de/europe/monaco/monaco-261230.osm.pbf", "9f15a769c9d95ca453044715339aa6b60498ac6715c2df13e8f0036840b47249", 8 * 1024**2)
DEM = ("https://copernicus-dem-30m.s3.amazonaws.com/Copernicus_DSM_COG_10_N43_00_E007_00_DEM/Copernicus_DSM_COG_10_N43_00_E007_00_DEM.tif", "234bb778988bde3a554a45184b8328e67accd8187d2b8745a4c456d41edd6466", 32 * 1024**2)
LICENSE = "https://documentation.dataspace.copernicus.eu/APIs/SentinelHub/Data/DEM/resources/license/License-COPDEM-30.pdf"

def sha(path):
    with path.open('rb') as f:
        h = hashlib.sha256()
        for chunk in iter(lambda: f.read(1024**2), b''): h.update(chunk)
    return h.hexdigest()

def acquire(path, record, local):
    url, expected, limit = record
    if path.exists():
        if path.is_file() and path.stat().st_size <= limit and sha(path) == expected: return
        raise SystemExit(f"Existing input differs from pinned fixture, not overwritten: {path}. Use a new --work directory.")
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        temp = Path(tmp.name)
        try:
            source = Path(local).open('rb') if local else urllib.request.urlopen(url, timeout=60)
            with source:
                n = 0
                while chunk := source.read(1024**2):
                    n += len(chunk)
                    if n > limit: raise ValueError(f"Input exceeds {limit} bytes")
                    tmp.write(chunk)
            tmp.flush()
            tmp.close()
            if sha(temp) != expected: raise ValueError(f"Source hash differs from pinned fixture: {url}")
            temp.chmod(0o644)
            temp.rename(path)
        except BaseException:
            temp.unlink(missing_ok=True)
            raise

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--work', type=Path, default=SCRIPT/'work')
parser.add_argument('--pbf', type=Path, help='Use previously downloaded exact pinned PBF, no network for this file')
parser.add_argument('--dem', type=Path, help='Use previously downloaded exact pinned DEM, no network for this file')
parser.add_argument('--accept-dem-license', action='store_true', help=f'Confirm operator accepts DEM license {LICENSE}')
args = parser.parse_args()
if not args.accept_dem_license:
    raise SystemExit(f"Read DEM license {LICENSE}, then rerun with --accept-dem-license. No download performed.")
root=args.work.resolve(); root.mkdir(parents=True,exist_ok=True)
marker=root/'.rustmap-monaco-scene3d'
if not marker.exists():
    if any(root.iterdir()): raise SystemExit(f"Not an empty dedicated fixture directory: {root}; choose a new --work directory.")
    marker.write_text('RustMap Monaco pinned scene fixture v1\n',encoding='utf-8')
if marker.is_symlink() or marker.read_text(encoding='utf-8') != 'RustMap Monaco pinned scene fixture v1\n':
    raise SystemExit('Invalid fixture ownership marker, refusing to write')
for child in root.iterdir():
    if child.is_symlink(): raise SystemExit(f'Refusing symlinked fixture output: {child}')
data=root/'data'; src=root/'source'; data.mkdir(exist_ok=True); src.mkdir(exist_ok=True)
for child in (*data.iterdir(), *src.iterdir()):
    if child.is_symlink(): raise SystemExit(f'Refusing symlinked fixture output: {child}')
acquire(src/'monaco.osm.pbf',PBF,args.pbf)
acquire(src/'copdem-glo30-n43e007.tif',DEM,args.dem)
ogr.UseExceptions(); gdal.UseExceptions()
# Regenerate only a disposable staging GPKG. The pinned inputs and operator
# projects are never removed. Persist final generated data only in --work.
staging = tempfile.TemporaryDirectory(dir=root)
gpkg=Path(staging.name)/'source.gpkg'
subprocess.run(['ogr2ogr','-f','GPKG',str(gpkg),str(src/'monaco.osm.pbf'),'multipolygons','lines','points','-gt','1000'],check=True)
s=ogr.Open(str(gpkg)); out=collections.defaultdict(list); coast=[]
def tags(f):
 d={k:v for k,v in f.items().items() if v is not None and k!='other_tags'}
 for k,v in re.findall(r'"((?:\\.|[^"\\])*)"\s*=>\s*"((?:\\.|[^"\\])*)"',f['other_tags'] or ''):
  # preserve literal OSM values, decode the two escaped hstore characters
  d[k.replace(r'\"','"').replace(r'\\','\\')]=v.replace(r'\"','"').replace(r'\\','\\')
 return {k:v for k,v in d.items() if k in {'osm_id','osm_way_id','building','building:levels','height','natural','landuse','leisure','amenity','highway','waterway','tunnel','bridge','surface','roof:shape','roof:colour','building:colour'}}
def add(k,g,props):
 if g is not None and not g.IsEmpty():
  out[k].append({'type':'Feature','geometry':json.loads(g.ExportToJson()),'properties':props})
for f in s.GetLayerByName('multipolygons'):
 d=tags(f); g=f.GetGeometryRef(); natural=d.get('natural'); landuse=d.get('landuse'); leisure=d.get('leisure'); building=d.get('building')
 if building and building!='no':
  add('buildings',g,d)
 elif natural in {'water','bay','strait'} or leisure=='swimming_pool' or landuse=='reservoir':add('water',g,d)
 elif natural=='wood' or landuse=='forest':add('forest',g,d)
 elif natural in {'grassland','scrub'} or landuse in {'grass','flowerbed','meadow','recreation_ground'} or leisure in {'park','garden','pitch'}:add('parks',g,d)
 elif natural in {'beach','bare_rock','sand','shingle'}:add('rock',g,d)
 elif landuse in {'residential','commercial','retail','industrial','railway','construction'}:add('urban',g,d)
for f in s.GetLayerByName('lines'):
 d=tags(f);g=f.GetGeometryRef()
 if d.get('natural')=='coastline':coast.append(g.Clone());add('coastlines',g,d)
 h=d.get('highway')
 if h in {'motorway','trunk','primary','secondary','tertiary','motorway_link','trunk_link','primary_link','secondary_link','tertiary_link','raceway'} and d.get('tunnel')!='yes':add('major-roads',g,d)
 elif h in {'residential','living_street','unclassified','service','pedestrian'} and d.get('tunnel')!='yes':add('minor-roads',g,d)
 elif h in {'footway','path','steps','cycleway'} and d.get('tunnel')!='yes':add('paths',g,d)
 elif d.get('waterway') in {'river','stream','canal'}:add('streams',g,d)
for f in s.GetLayerByName('points'):
 d=tags(f);g=f.GetGeometryRef()
 if d.get('natural')=='tree':add('trees',g,d)
 elif d.get('highway')=='street_lamp':add('lamps',g,d)
# A bounded real ocean polygon; both ends of actual OSM coastline lie outside this smaller rectangle.
# GEOS nodes coastline and AOI boundary, polygonizes, then selects the open Mediterranean polygon.
# Never extend missing coastline. No imagery-derived invented shore.
box=ogr.CreateGeometryFromWkt('POLYGON ((7.417 43.725,7.443 43.725,7.443 43.749,7.417 43.749,7.417 43.725))')
co=ogr.Geometry(ogr.wkbMultiLineString)
for g in coast: co.AddGeometry(g)
noded=co.Intersection(box).Union(box.Boundary()); polys=noded.Polygonize(); seed=ogr.CreateGeometryFromWkt('POINT (7.442 43.726)')
sea=[]
for i in range(polys.GetGeometryCount()):
 g=polys.GetGeometryRef(i)
 if g.Contains(seed):sea.append(g.Clone())
if len(sea)!=1: raise RuntimeError(f'coastline polygonization failed; found {len(sea)} sea polygons')
add('land',box.Difference(sea[0]),{'derived_from':'Complement of real OSM coastline sea polygon within bounded AOI; background only, no assumption of landuse'})
add('sea',sea[0],{'natural':'water','name':'Mediterranean Sea','derived_from':'OSM coastline clipped at declared AOI; no extrapolation'})
for k,v in out.items():
 (data/(k+'.geojson')).write_text(json.dumps({'type':'FeatureCollection','features':v},ensure_ascii=False,separators=(',',':')),encoding='utf-8')
# One universal style includes normal 2D paint and optional 3D assets/materials.
style=json.loads((SCRIPT/'style.json').read_text(encoding='utf-8'))
style['layers']=[layer for layer in style['layers'] if out[layer['id']]]
(root/'config.json').write_text(json.dumps(style,indent=2,ensure_ascii=False),encoding='utf-8')
# Explicit no-data remains metadata; source crop has no void pixels.
gdal.Translate(str(data/'dem-native.tif'),str(src/'copdem-glo30-n43e007.tif'),projWin=[7.403,43.761,7.455,43.720],noData=-9999,creationOptions=['COMPRESS=DEFLATE','TILED=YES'])
(root/'dem-registry.json').write_text(json.dumps([{'id':'monaco-copdem','title':'Copernicus GLO-30 DSM (EGM2008 metres)','path':'data/dem-native.tif','target_epsg':32632,'units':'metres'}],indent=2))
counts={k:len(v) for k,v in sorted(out.items())}
heights=collections.Counter('supplied height' if f['properties'].get('height') else 'building:levels only' if f['properties'].get('building:levels') else 'no source height or levels' for f in out['buildings'])
print('counts',counts,'building source height provenance',dict(heights),'sea polygon area deg²',sea[0].GetArea())

manifest = {
    'synthetic_not_satellite_imagery': True,
    'source': {'osm': {'url': PBF[0], 'sha256': PBF[1], 'publisher_md5': '6de4ee2f1049aef660f4361beac2f0a4', 'license': 'ODbL 1.0', 'attribution_url': 'https://www.openstreetmap.org/copyright'},
    'dem': {'url': DEM[0], 'sha256': DEM[1], 'license': LICENSE, 'source_type': 'DSM, nominal 30m, WGS84/EGM2008 numeric metres', 'attribution': style['attribution']}},
    'dem_crop': {'bbox': [7.403,43.720,7.455,43.761], 'nodata': -9999, 'resolution_degrees': 1/3600},
    'sea_mask_bbox':[7.417,43.725,7.443,43.749], 'feature_counts': counts, 'building_heights': dict(heights),
    'files': {str(p.relative_to(root)):{'bytes':p.stat().st_size,'sha256':sha(p)} for p in list(data.glob('*.geojson'))+list(data.glob('*.tif'))+[root/'config.json',root/'dem-registry.json']},
    'gdal': gdal.VersionInfo(),
}
(root/'manifest.json').write_text(json.dumps(manifest,indent=2,ensure_ascii=False), encoding='utf-8')
g=None; f=None; s=None; staging.cleanup()
print(f'Prepared {root}; no database used. Render only synthetic imagery, preserve source attribution.')
