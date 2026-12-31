"""Bounded validation for operator-provided georeferenced imagery."""
import math
from pathlib import Path
from osgeo import gdal,osr,ogr

MAX_BYTES=128*1024**2
gdal.UseExceptions();osr.UseExceptions();ogr.UseExceptions()

def inspect_imagery(path:Path,selected):
    """Spatial coverage proof from actual raster footprint (not a label or
    an assumption that all pixels are unmasked or satellite observations)."""
    if not path.is_file() or not 0<path.stat().st_size<=MAX_BYTES:raise ValueError('Imagery must be a physical local GeoTIFF/COG, max 128 MiB')
    with path.open('rb') as f:
        if f.read(4) not in (b'II*\0',b'MM\0*',b'II+\0',b'MM\0+'):raise ValueError('Imagery must be a physical GeoTIFF/COG')
    # Prevent sidecar/network-dependent PROJ metadata from changing dataset meaning.
    gdal.SetConfigOption('PROJ_NETWORK','OFF');gdal.SetConfigOption('GDAL_PAM_ENABLED','NO')
    ds=gdal.OpenEx(str(path),gdal.OF_RASTER|gdal.OF_READONLY,allowed_drivers=['GTiff'])
    if ds is None or ds.RasterCount not in (1,3,4) or not 0<ds.RasterXSize*ds.RasterYSize<=64_000_000:raise ValueError('Need physical georeferenced TIFF, ≤64M pixels, 1/3/4 bands')
    gt=ds.GetGeoTransform(can_return_null=True);src=ds.GetSpatialRef()
    if not gt or not src or not all(map(math.isfinite,gt)) or abs(gt[1]*gt[5]-gt[2]*gt[4])<1e-18:raise ValueError('Imagery is missing a valid CRS/geotransform')
    # Renderable visual imagery, not elevation / arbitrary science band values.
    bands=[ds.GetRasterBand(n) for n in range(1,ds.RasterCount+1)]
    if any(b.DataType!=gdal.GDT_Byte for b in bands):raise ValueError('Imagery must contain byte visual bands; prepare scientific rasters as RGB/gray TIFF first')
    if ds.RasterCount==1 and bands[0].GetColorInterpretation()==gdal.GCI_PaletteIndex:raise ValueError('Expand palette-indexed imagery to RGB first')
    src.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    target=osr.SpatialReference();target.ImportFromEPSG(4326);target.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    transform=osr.CoordinateTransformation(src,target);w,h=ds.RasterXSize,ds.RasterYSize
    # Densify on all edges to avoid assuming a rectangle in another CRS.
    points=[]
    for a,b in [((0,0),(w,0)),((w,0),(w,h)),((w,h),(0,h)),((0,h),(0,0))]:
        for i in range(32):
            t=i/32;x=a[0]+(b[0]-a[0])*t;y=a[1]+(b[1]-a[1])*t
            lon,lat,_=transform.TransformPoint(*gdal.ApplyGeoTransform(gt,x,y))
            if not (math.isfinite(lon) and math.isfinite(lat) and -180<=lon<=180 and -90<=lat<=90):raise ValueError('Imagery footprint transform outside geographic bounds')
            points.append((lon,lat))
    bounds=[min(p[0] for p in points),min(p[1] for p in points),max(p[0] for p in points),max(p[1] for p in points)]
    if bounds[2]-bounds[0]>180:raise ValueError('Split antimeridian imagery explicitly for this regional example')
    ring=ogr.Geometry(ogr.wkbLinearRing)
    for x,y in points+[points[0]]:ring.AddPoint_2D(x,y)
    footprint=ogr.Geometry(ogr.wkbPolygon);footprint.AddGeometry(ring)
    left,bottom,right,top=selected
    region=ogr.CreateGeometryFromWkt(f'POLYGON (({left} {bottom},{right} {bottom},{right} {top},{left} {top},{left} {bottom}))')
    overlap=footprint.Intersection(region)
    if overlap is None or overlap.IsEmpty() or overlap.GetArea()<=0:raise ValueError('Imagery geographic footprint does not overlap selected PBF bounds')
    e=overlap.GetEnvelope();overlap_bbox=[e[0],e[2],e[1],e[3]]
    # Ground spacing from local transformed adjacent pixel centres, not EPSG:3857 metres relabelled as ground.
    def ll(x,y):return transform.TransformPoint(*gdal.ApplyGeoTransform(gt,x,y))[:2]
    def dist(a,b):
        p1,p2=map(math.radians,(a[1],b[1]));dlat=p2-p1;dlon=math.radians(b[0]-a[0]);v=math.sin(dlat/2)**2+math.cos(p1)*math.cos(p2)*math.sin(dlon/2)**2
        return 2*6371008.8*math.asin(math.sqrt(min(1,max(0,v))))
    centre=ll(w/2,h/2);gsd=[dist(centre,ll(w/2+1,h/2)),dist(centre,ll(w/2,h/2+1))]
    if not all(math.isfinite(v) and v>0 for v in gsd):raise ValueError('Invalid native imagery pixel spacing')
    result={'dimensions':[w,h],'bands':ds.RasterCount,'source_crs':src.GetAuthorityCode(None) or 'custom georeferenced CRS','footprint_bbox':bounds,'overlap_bbox':overlap_bbox,'selected_footprint_coverage_fraction':min(1.0,overlap.GetArea()/region.GetArea()),'native_ground_pixel_spacing_m_at_center_approx':gsd,'may_have_internal_nodata_or_mask':any(b.GetNoDataValue() is not None or not(b.GetMaskFlags()&gdal.GMF_ALL_VALID) for b in bands),'footprint_only_not_valid_pixel_coverage':True}
    bands=None;ds=None;return result
