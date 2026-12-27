from osgeo import gdal,osr
import sys
gdal.UseExceptions()
path,layer,source_crs=sys.argv[1:]
ds=gdal.OpenEx(path,gdal.OF_VECTOR|gdal.OF_READONLY,allowed_drivers=['GPKG'],open_options=['LIST_ALL_TABLES=NO'])
if ds is None or ds.GetDriver().ShortName!='GPKG':raise ValueError('not GPKG')
selected=ds.GetLayerByName(layer)
if selected is None:raise ValueError('layer unavailable')
declared=selected.GetSpatialRef()
if declared is None:raise ValueError('missing CRS')
expected=osr.SpatialReference()
if expected.SetFromUserInput(source_crs)!=0:raise ValueError('invalid EPSG')
for crs in (declared,expected):crs.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
if not bool(declared.IsSame(expected)):raise ValueError('conflicting source CRS')
options=gdal.VectorTranslateOptions(options=['-f','GeoJSON','-s_srs',source_crs,'-t_srs','EPSG:4326','-lco','RFC7946=YES','-lco','WRITE_BBOX=NO','-nln','data','-limit','100001','-nomd','-noNativeData',layer])
# Layer is an explicit validated name, not SQL or additional command arguments.
# Python VectorTranslate uses the selected read-only GDAL dataset; stdout is
# bounded by Rust and the output data is normalized/validated again.
result=gdal.VectorTranslate('/vsistdout/',ds,options=options)
if result is None:raise ValueError('vector translation failed')
result=None
ds=None
