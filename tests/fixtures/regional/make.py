"""Generate deterministic **synthetic test-only** local raster and vector fixtures.
No copied commercial map, real topography or external service. The center is
an arbitrary test location; numeric heights are intentionally artificial.
"""
import json,math
from pathlib import Path
from osgeo import gdal,osr
import numpy as np
gdal.UseExceptions()
ROOT=Path(__file__).parent
DATA=ROOT/"data";DATA.mkdir(exist_ok=True)
lon,lat=37.62,54.19
srs=osr.SpatialReference();srs.ImportFromEPSG(32637);srs.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
wgs=osr.SpatialReference();wgs.ImportFromEPSG(4326);wgs.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
fwd=osr.CoordinateTransformation(wgs,srs);rev=osr.CoordinateTransformation(srs,wgs)
cx,cy,_=fwd.TransformPoint(lon,lat)
n=180;res=50
gt=[cx-n*res/2,res,0,cy+n*res/2,0,-res]
x,y=np.meshgrid(np.linspace(-4.5,4.5,n),np.linspace(-4.5,4.5,n))
a=(200+40*np.sin(x*.8)*np.cos(y*.7)+20*np.sin((x+y)*1.5)+15*y).astype(np.float32)
dem=gdal.GetDriverByName("GTiff").Create(str(DATA/"test-dem.tif"),n,n,1,gdal.GDT_Float32,options=["COMPRESS=DEFLATE","PREDICTOR=3"])
dem.SetGeoTransform(gt);dem.SetProjection(srs.ExportToWkt());dem.GetRasterBand(1).SetNoDataValue(-9999);dem.GetRasterBand(1).WriteArray(a);dem.FlushCache();dem=None
rgb=gdal.GetDriverByName("GTiff").Create(str(DATA/"test-relief.tif"),n,n,3,gdal.GDT_Byte,options=["COMPRESS=DEFLATE"])
rgb.SetGeoTransform(gt);rgb.SetProjection(srs.ExportToWkt())
for band,values in enumerate((a*.2+118,a*.15+126,a*.08+100),1):
 rgb.GetRasterBand(band).WriteArray(values.astype(np.uint8));rgb.GetRasterBand(band).SetColorInterpretation(gdal.GCI_RedBand+band-1)
rgb.FlushCache();rgb=None
features=[]
for k in range(12):
 points=[]
 for j in range(240):
  xx=cx-3000+j*6000/239
  yy=cy-2700+k*450+80*math.sin(j*.1)+15*math.sin(j*.8)
  a,b,_=rev.TransformPoint(xx,yy);points.append([round(a,7),round(b,7)])
 features.append({"type":"Feature","properties":{"ELEV":100+k*20},"geometry":{"type":"LineString","coordinates":points}})
(DATA/"test-contours.geojson").write_text(json.dumps({"type":"FeatureCollection","features":features},separators=(",",":"))+"\n")
(ROOT/"dem-registry.json").write_text(json.dumps([{"id":"test-dem","title":"Synthetic DEM test only","path":"data/test-dem.tif","target_epsg":32637}])+"\n")
