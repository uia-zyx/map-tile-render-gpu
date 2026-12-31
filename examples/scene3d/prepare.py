#!/usr/bin/env python3
"""Run with GDAL Python installed. Derive compact public OSM/DEM gallery fixture."""
from osgeo import ogr,gdal
from pathlib import Path
import json,re,hashlib,collections,subprocess,math
import argparse, tempfile, math
from synthetic_vehicles import illustrative_vehicles, vehicle_layers
from fixture_assets import engine_assets
from scene_catalog import write_catalog
from imagery_source import inspect_imagery
from regional_sources import (PBF_URL,PBF_SHA,DEM_ROOT,MONACO_DEM_SHA,LICENSE,PBF_CAP,DEM_TILE_CAP,DEM_TOTAL_CAP,
    sha,atomic_json,pbf_url,acquire,checked_bbox,bbox_intersection,pbf_header_bounds,dem_tiles,validate_dem_tile)
SCRIPT=Path(__file__).resolve().parent
parser=argparse.ArgumentParser(description='Prepare isolated 3D demo from a regional OSM PBF and matching public DEM')
parser.add_argument('--work',type=Path,default=SCRIPT/'work')
source=parser.add_mutually_exclusive_group()
source.add_argument('--pbf',type=Path,help='Local regional OSM PBF; any region within example limits')
source.add_argument('--pbf-url',help='Explicit public HTTPS Geofabrik OSM PBF URL')
parser.add_argument('--pbf-sha256',help='Optional independently known SHA256 for custom PBF')
parser.add_argument('--bbox',nargs=4,type=float,metavar=('WEST','SOUTH','EAST','NORTH'),help='Optional subset of PBF extent; defaults to full header bbox')
dem=parser.add_mutually_exclusive_group()
dem.add_argument('--dem',type=Path,help='Previously downloaded matching Copernicus tile if selected extent needs exactly one')
dem.add_argument('--dem-dir',type=Path,help='Use exact public Copernicus tile filenames in this directory; offline mode')
parser.add_argument('--sea-seed',nargs=2,type=float,metavar=('LON','LAT'),help='Optional known sea point used only if real OSM coastline fully partitions selected bbox')
parser.add_argument('--vehicles-per-km',type=float,default=5,help='Illustrative sparse road models per km; 0 disables, max 30')
parser.add_argument('--vehicle-seed',type=int,default=1,help='Deterministic illustrative placement seed')
parser.add_argument('--imagery',type=Path,help='Optional operator-owned/licensed local georeferenced GeoTIFF/COG')
parser.add_argument('--imagery-attribution',help='Required source credit/licence for a new imagery input')
parser.add_argument('--imagery-kind',choices=['aerial','satellite','other','unknown'],help='Operator-declared input provenance (not inferred by the renderer)')
parser.add_argument('--accept-dem-license',action='store_true',help=f'Confirm operator accepts DEM license {LICENSE}')
args=parser.parse_args()
if not 0<=args.vehicles_per_km<=30 or not 0<=args.vehicle_seed<=0xffffffff:parser.error("vehicles-per-km 0..30, vehicle-seed uint32")
if args.imagery_kind and not args.imagery:parser.error('--imagery-kind requires a new --imagery input')
if args.imagery and not args.imagery_attribution:parser.error('--imagery-attribution is required with --imagery')
if args.imagery_attribution and (len(args.imagery_attribution)>500 or any(ord(c)<32 for c in args.imagery_attribution)):parser.error('Invalid imagery credit')
if not args.accept_dem_license: raise SystemExit(f'Read DEM license {LICENSE}, then rerun with --accept-dem-license. No download performed.')
if args.pbf_url: pbf_url(args.pbf_url)
if args.bbox: checked_bbox(args.bbox); dem_tiles(args.bbox)
# Verify the ready, embedded repository asset pack before acquiring data.
asset_registry=engine_assets(SCRIPT)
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
ledger_path=src/'sources.json'
ledger=json.loads(ledger_path.read_text(encoding='utf-8')) if ledger_path.exists() else {}
# Version-1 fixture migration: only verified original pinned bytes qualify for adoption.
old_pbf=src/'monaco.osm.pbf'
if old_pbf.exists() and not (src/'region.osm.pbf').exists():
    if sha(old_pbf)!=PBF_SHA: raise ValueError('Old fixture PBF does not match pinned bytes; choose a fresh --work')
    old_pbf.rename(src/'region.osm.pbf')
    ledger['pbf']={'url':PBF_URL,'file':'region.osm.pbf','bytes':(src/'region.osm.pbf').stat().st_size,'sha256':PBF_SHA,'checksum_basis':'expected SHA256 verified','etag':None}
    atomic_json(ledger_path,ledger)
custom=bool(args.pbf or args.pbf_url)
url=args.pbf_url or (None if args.pbf else ledger.get('pbf',{}).get('url') if ledger.get('pbf') else PBF_URL)
if args.pbf_url and ledger.get('pbf') and ledger['pbf'].get('url')!=args.pbf_url:raise ValueError('Requested URL differs from initialized fixture; choose a fresh --work')
expected=args.pbf_sha256.lower() if args.pbf_sha256 else PBF_SHA if not custom and not ledger.get('pbf') else None
pbf=src/'region.osm.pbf'
pbf_record=acquire(pbf,url=url,expected=expected,cap=PBF_CAP,local=args.pbf,ledger=ledger,key='pbf')
if pbf_record['sha256']==PBF_SHA:pbf_record['publisher_md5']='6de4ee2f1049aef660f4361beac2f0a4'
atomic_json(ledger_path,ledger)
header_bbox=pbf_header_bounds(pbf)
if header_bbox and args.bbox and bbox_intersection(header_bbox,args.bbox)!=list(args.bbox):
    raise ValueError('--bbox must be entirely within the OSM PBF header extent')
previous=json.loads((root/'manifest.json').read_text(encoding='utf-8')) if (root/'manifest.json').exists() else {}
previous_bbox=previous.get('bbox')
if header_bbox:
    selected=checked_bbox(args.bbox or previous_bbox or header_bbox)
    if previous_bbox and previous_bbox!=selected:raise ValueError('Selected bbox differs from prepared fixture; choose a fresh --work')
    if bbox_intersection(header_bbox,selected)!=selected:raise ValueError('Selected bbox outside PBF extent')
    basis='explicit PBF subset' if args.bbox or selected!=header_bbox else 'OSM PBF header bbox'
    tile_plan=dem_tiles(selected) # fail before expensive extraction or any DEM download
else:selected=None
# A successful previous preparation can be reused without reparsing OSM or
# rewarping DEM. Recipe includes source, selected bounds, style/asset registry,
# and executable data-processing scripts. Verify all bytes before reuse.
def recipe(image):
    return {'version':12,'osm_sha256':pbf_record['sha256'],'bbox':selected,'sea_seed':args.sea_seed,'vehicles_per_km':args.vehicles_per_km,'vehicle_seed':args.vehicle_seed,'imagery_sha256':image.get('sha256') if image else None,'imagery_kind':image.get('operator_declared_kind') if image else None,'imagery_attribution':image.get('attribution') if image else None,'grounding':'approximate-dsm','materials':asset_registry,'scripts':{name:sha(SCRIPT/name) for name in ('prepare.py','regional_sources.py','synthetic_vehicles.py','fixture_assets.py','imagery_source.py','style.json')}}

def reusable(old):
    if not old or selected is None or any((args.dem,args.dem_dir,args.imagery)) or old.get('scene_recipe')!=recipe(old.get('source',{}).get('imagery')):return False
    cached=old.get('source',{}).get('dem',{}).get('tiles',[])
    expected={key+'.tif' for _,_,key in tile_plan}
    if {r.get('file') for r in cached}!=expected:return False
    # Input bytes are immutable. Never quietly recover corrupted source bytes.
    for r in cached:
        f=src/'dem'/r['file']
        if not f.is_file() or f.is_symlink() or f.stat().st_size!=r['bytes'] or sha(f)!=r['sha256']:raise ValueError(f'Cached DEM source corrupted or missing: {f}; choose a fresh --work or restore the original bytes')
    files=old.get('files',{})
    if not files or len(files)>64:return False
    for name,r in files.items():
        f=(root/name).resolve()
        if not f.is_relative_to(root) or not f.is_file() or f.stat().st_size!=r['bytes'] or sha(f)!=r['sha256']:return False
    return True
if reusable(previous):
    write_catalog(root,previous)
    print(f'Reused verified prepared scene {root}: extent={selected}, asset packs and source bytes verified; no extraction/download needed.')
    raise SystemExit(0)
ogr.UseExceptions(); gdal.UseExceptions()
# Regenerate only a disposable staging GPKG. The pinned inputs and operator
# projects are never removed. Persist final generated data only in --work.
import shutil
if shutil.disk_usage(root).free < max(512*1024**2,10*pbf.stat().st_size):raise ValueError('Insufficient temporary disk budget for regional geometry extraction')
staging = tempfile.TemporaryDirectory(dir=root)
gpkg=Path(staging.name)/'source.gpkg'
# OSM default config may classify closed building:part ways as lines.
# Use a private copy of GDAL's existing config with that one polygon key added;
# do not modify global driver rules or turn open/area=no ways into polygons.
from regional_sources import building_part_osm_config
stock_config=gdal.FindFile('gdal','osmconf.ini')
if not stock_config:raise ValueError('GDAL OSM configuration unavailable')
local_config=Path(staging.name)/'osmconf.ini'
local_config.write_text(building_part_osm_config(Path(stock_config).read_text(encoding='utf-8')),encoding='utf-8')
subprocess.run(['ogr2ogr','-oo',f'CONFIG_FILE={local_config}','-f','GPKG',str(gpkg),str(pbf),'multipolygons','lines','points','-gt','1000'],check=True,timeout=600)
s=ogr.Open(str(gpkg)); out=collections.defaultdict(list); coast=[]
# GDAL feature extents are a transparent fallback if OSMHeader omits bounds.
if selected is None:
    extents=[l.GetExtent() for l in s if l.GetFeatureCount()]
    if not extents:raise ValueError('PBF contains no usable geometry')
    extent=checked_bbox([min(e[0] for e in extents),min(e[2] for e in extents),max(e[1] for e in extents),max(e[3] for e in extents)])
    selected=checked_bbox(args.bbox or previous_bbox or extent)
    if previous_bbox and previous_bbox!=selected:raise ValueError('Selected bbox differs from prepared fixture; choose a fresh --work')
    if bbox_intersection(extent,selected)!=selected:raise ValueError('--bbox must be inside extracted feature extent')
    basis='explicit PBF subset (header absent)' if args.bbox else 'GDAL extracted feature extent (header absent)'
    tile_plan=dem_tiles(selected)
# Clip renderable geometry to selected area and cap output. Complete OSM ways
# may otherwise include members beyond the extract header.
def rectangle(b):
    w,s,e,n=b; return ogr.CreateGeometryFromWkt(f'POLYGON (({w} {s},{e} {s},{e} {n},{w} {n},{w} {s}))')
box=rectangle(selected);feature_count=0
for layer in s:layer.SetSpatialFilterRect(*selected)

def tags(f):
 d={k:v for k,v in f.items().items() if v is not None and k!='other_tags'}
 for k,v in re.findall(r'"((?:\\.|[^"\\])*)"\s*=>\s*"((?:\\.|[^"\\])*)"',f['other_tags'] or ''):
  # preserve literal OSM values, decode the two escaped hstore characters
  d[k.replace(r'\"','"').replace(r'\\','\\')]=v.replace(r'\"','"').replace(r'\\','\\')
 return {k:v for k,v in d.items() if k in {'osm_id','osm_way_id','building','building:levels','building:part','building:min_level','height','min_height','roof:height','roof:orientation','roof:direction','roof:levels','natural','landuse','leisure','amenity','highway','waterway','tunnel','bridge','surface','width','lanes','lanes:forward','lanes:backward','lanes:both_ways','oneway','lane_markings','centreline','centerline','roof:shape','roof:material','roof:colour','roof:color','building:material','building:colour','building:color'}}
def add(k,g,props,clip=True):
 global feature_count
 if g is not None and not g.IsEmpty():
  if clip:
   if not g.Intersects(box): return
   if not g.Within(box):
    try:g=g.Intersection(box)
    except RuntimeError:return
    if g is None or g.IsEmpty():return
  feature_count+=1
  if feature_count>250000:raise ValueError('Selected region exceeds 250,000 renderable features. Choose a smaller --bbox.')
  out[k].append({'type':'Feature','geometry':json.loads(g.ExportToJson()),'properties':props})
for f in s.GetLayerByName('multipolygons'):
 d=tags(f); g=f.GetGeometryRef(); natural=d.get('natural'); landuse=d.get('landuse'); leisure=d.get('leisure'); building=d.get('building');part=d.get('building:part')
 if (building and building!='no') or (part and part!='no'):
  if part and part!='no' and (g is None or g.GetGeometryName() not in ('POLYGON','MULTIPOLYGON') or not g.IsValid()):continue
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
# Base ground is a neutral terrain background, not inferred land use. Only
# derive sea where an explicitly known sea seed and actual coastline partition
# a bounded rectangle. Never extend missing coastline or guess water elsewhere.
mask_bounds=None; sea=[]; is_monaco=pbf_record['sha256']==PBF_SHA
seed=args.sea_seed
if is_monaco and seed is None:
    try:mask_bounds=bbox_intersection(selected,[7.417,43.725,7.443,43.749])
    except ValueError:mask_bounds=None
    seed=next(([x,y] for x,y in [(7.442,43.726),(7.436,43.731),(7.433,43.732)] if mask_bounds and mask_bounds[0]<x<mask_bounds[2] and mask_bounds[1]<y<mask_bounds[3]),None)
elif seed:mask_bounds=selected
if mask_bounds and seed and coast:
    mask=rectangle(mask_bounds); point=ogr.CreateGeometryFromWkt(f'POINT ({seed[0]} {seed[1]})')
    if mask.Contains(point):
        co=ogr.Geometry(ogr.wkbMultiLineString)
        for g in coast:co.AddGeometry(g)
        clipped=co.Intersection(mask)
        if clipped is not None and not clipped.IsEmpty():
            polys=clipped.Union(mask.Boundary()).Polygonize()
            for i in range(polys.GetGeometryCount()):
                g=polys.GetGeometryRef(i)
                if g.Contains(point) and g.GetArea()<mask.GetArea()*0.999999:sea.append(g.Clone())
if len(sea)==1:
    add('land',box.Difference(sea[0]),{'derived_from':'Neutral terrain background; coastline-derived sea removed'},False)
    add('sea',sea[0],{'natural':'water','derived_from':'Actual OSM coastline polygonized with approved sea seed; no extrapolation'},False)
else:
    if args.sea_seed:raise ValueError('Selected coastline does not fully partition the requested bounds at --sea-seed; no sea guessed')
    mask_bounds=None;add('land',box,{'derived_from':'Neutral terrain background; no assumptions about land use'},False)
# Generate a default camera from selected region, using curated Monaco center only
# when present. For unknown regions, choose an occupied cell of a bounded grid.
style=json.loads((SCRIPT/'style.json').read_text(encoding='utf-8'))
out.update(illustrative_vehicles(out['major-roads']+out['minor-roads'],args.vehicles_per_km,args.vehicle_seed))
style['layers'].extend(vehicle_layers())
out['illustrative-park-trees']=[dict(type='Feature',geometry=f['geometry'],properties=dict(f['properties'],illustrative_canopy=True)) for f in out['parks'] if f['properties'].get('leisure') in ('park','garden')]

style['layers']=[layer for layer in style['layers'] if out[layer['id']]]
w,south,e,n=selected
if is_monaco and w<7.4293<e and south<43.738<n:lon,lat=7.4293,43.738; zoom=17
else:
    bins=collections.Counter();positions={}
    for key in ('buildings','major-roads','minor-roads','parks','forest'):
        for feature in out[key]:
            g=ogr.CreateGeometryFromJson(json.dumps(feature['geometry']));en=g.GetEnvelope();lon=(en[0]+en[1])/2;lat=(en[2]+en[3])/2
            x=min(15,max(0,int((lon-w)/(e-w)*16)));y=min(15,max(0,int((lat-south)/(n-south)*16)))
            bins[x,y]+=1;positions[x,y]=(lon,lat)
    lon,lat=positions[bins.most_common(1)[0][0]] if bins else ((w+e)/2,(south+n)/2)
    zoom=max(10,min(18,int(math.log2(360/max(e-w,n-south)))+1))
style['view']={'lon':lon,'lat':lat,'zoom':zoom}
image_record=None
image_path=data/'real-imagery.tif'
if args.imagery or image_path.exists():
    previous_image=previous.get('source',{}).get('imagery',{})
    credit=args.imagery_attribution or previous_image.get('attribution')
    if not credit:raise ValueError('Imagery has no recorded attribution; specify --imagery-attribution')
    if previous_image.get('attribution') and credit!=previous_image['attribution']:raise ValueError('Imagery attribution changed; choose fresh --work')
    declared_kind=args.imagery_kind or previous_image.get('operator_declared_kind') or 'unknown'
    if previous_image.get('operator_declared_kind') and declared_kind!=previous_image['operator_declared_kind']:raise ValueError('Imagery source type changed; choose fresh --work')
    # Inspect the explicit local source first; invalid/non-overlapping files are
    # rejected before copying into the immutable fixture cache.
    metadata=inspect_imagery(args.imagery or image_path,selected)
    image_record=acquire(image_path,url=None,expected=None,cap=128*1024**2,local=args.imagery,ledger=ledger,key='imagery')
    image_record=dict(image_record,attribution=credit,layer_id='real-imagery',operator_declared_kind=declared_kind,georeferenced_operator_input=True,**metadata)
    atomic_json(ledger_path,ledger)
    style['layers'].append({'id':'real-imagery','title':'Operator georeferenced imagery (optional)','kind':'raster','path':'data/real-imagery.tif','visible':False,'opacity':1.0})
    style['attribution']+=' | '+credit

# Match selected PBF extent exactly. Offline tile overrides must match
# geographic cell and numeric DEM metadata. No replacement imagery or fake elevations.
dem_cache=src/'dem';dem_cache.mkdir(exist_ok=True)
if dem_cache.is_symlink() or any(x.is_symlink() for x in dem_cache.iterdir()):raise ValueError('Refusing symlinked DEM cache')
if args.dem and len(tile_plan)!=1:raise ValueError('--dem is only for a single matching 1° tile; use --dem-dir for multiple')
records=[];paths=[];budget=DEM_TOTAL_CAP
for la,lo,key in tile_plan:
    path=dem_cache/(key+'.tif');source_url=f'{DEM_ROOT}{key}/{key}.tif'
    local=args.dem or (args.dem_dir/(key+'.tif') if args.dem_dir else None)
    historical=src/'copdem-glo30-n43e007.tif'
    if not local and key=='Copernicus_DSM_COG_10_N43_00_E007_00_DEM' and historical.exists():local=historical
    expected=MONACO_DEM_SHA if key=='Copernicus_DSM_COG_10_N43_00_E007_00_DEM' else None
    record=acquire(path,url=source_url,expected=expected,cap=min(DEM_TILE_CAP,budget),local=local,ledger=ledger,key=key)
    validate_dem_tile(gdal,path,la,lo);atomic_json(ledger_path,ledger)
    records.append(record);paths.append(str(path));budget-=record['bytes']
# Explicit output resolution: never upsample native ~30m data; large extents
# get coarser resolution under a bounded 900k-cell budget. Record actual resolution.
resolution=max(1/3600,math.sqrt((e-w)*(n-south)/850000))
vrt=gdal.BuildVRT(str(Path(staging.name)/'mosaic.vrt'),paths)
if vrt is None:raise ValueError('Could not construct real DEM mosaic')
ras=gdal.Warp(str(data/'dem-native.tif'),vrt,format='GTiff',outputBounds=selected,xRes=resolution,yRes=resolution,dstSRS='EPSG:4326',resampleAlg='bilinear',dstNodata=-9999,creationOptions=['COMPRESS=DEFLATE','TILED=YES'])
if ras is None or ras.RasterXSize*ras.RasterYSize>1_000_000:raise ValueError('DEM mosaic exceeds bounded output cells')
import numpy as np
heights_array=ras.GetRasterBand(1).ReadAsArray();valid=np.isfinite(heights_array)&(heights_array!=-9999)
if not np.any(valid):raise ValueError('Actual DEM has no valid heights inside selected PBF extent')
dem_info={'bbox':selected,'nodata':-9999,'grid_size':[ras.RasterXSize,ras.RasterYSize],'resolution_degrees':[ras.GetGeoTransform()[1],-ras.GetGeoTransform()[5]],'valid_cells':int(valid.sum()),'coverage_fraction':float(valid.mean()),'min_m':float(heights_array[valid].min()),'max_m':float(heights_array[valid].max())}
ras=None;vrt=None
zone=min(60,max(1,int(((w+e)/2+180)//6)+1));epsg=(32600 if (south+n)/2>=0 else 32700)+zone
registry=[{'id':'region-copdem','title':'Copernicus GLO-30 DSM (EGM2008 metres)','path':'data/dem-native.tif','target_epsg':epsg,'units':'metres','surface_kind':'dsm','allow_approximate_grounding':True,'vertical_datum':'EGM2008'}]
for k,v in out.items():
 (data/(k+'.geojson')).write_text(json.dumps({'type':'FeatureCollection','features':v},ensure_ascii=False,separators=(',',':')),encoding='utf-8')
atomic_json(root/'dem-registry.json',registry);atomic_json(root/'config.json',style)
counts={k:len(v) for k,v in sorted(out.items())}
height_counts=collections.Counter('supplied height' if f['properties'].get('height') else 'building:levels only' if f['properties'].get('building:levels') else 'no source height or levels' for f in out['buildings'])
manifest={'synthetic_not_satellite_imagery':True,'source':{'osm':dict(pbf_record,license='ODbL 1.0',attribution_url='https://www.openstreetmap.org/copyright',header_bbox=header_bbox),'dem':{'tiles':records,'license':LICENSE,'source_type':'DSM, nominal 30m, WGS84/EGM2008 numeric metres','attribution':style['attribution']}},'asset_registry':asset_registry,'terrain_grounding':{'surface_kind':'dsm','allow_approximate_grounding':True,'grounding_mode':'approximate-dsm','vertical_datum':'EGM2008','not_bare_earth':True},'scene_recipe':recipe(image_record),'bbox':selected,'bbox_basis':basis,'dem_crop':dem_info,'sea_mask_bbox':mask_bounds,'feature_counts':counts,'building_heights':dict(height_counts),'building_parts':{'count':sum(bool(f['properties'].get('building:part')) and f['properties']['building:part']!='no' for f in out['buildings']),'source':'valid OSM tagged polygon geometries; isolated GDAL OSM configuration adds building:part to closed-way polygon classification'},'illustrative_park_canopy':{'not_observed_tree_locations':True,'placement':'park/garden polygons only'},'illustrative_vehicles':{'not_observed_traffic':True,'density_per_km':args.vehicles_per_km,'seed':args.vehicle_seed},'camera':style['view'],'files':{str(p.relative_to(root)):{'bytes':p.stat().st_size,'sha256':sha(p)} for p in list(data.glob('*.geojson'))+list(data.glob('*.tif'))+[root/'config.json',root/'dem-registry.json']},'gdal':gdal.VersionInfo()}
if image_record:manifest['source']['imagery']=image_record
atomic_json(root/'manifest.json',manifest)
write_catalog(root,manifest)
g=None;f=None;s=None;staging.cleanup()
print(f'Prepared {root}: extent={selected}, DEM tiles={len(records)}, grid={dem_info["grid_size"]}, features={counts}. No DB used; synthetic output only.')
