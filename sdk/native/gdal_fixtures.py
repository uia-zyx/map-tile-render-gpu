"""Generate original test-only RGB(A) and NoData GeoTIFFs using GDAL.
Run with system python that includes osgeo.gdal and numpy.
"""
from pathlib import Path
import sys
import numpy as np
from osgeo import gdal, osr
output = Path(sys.argv[1])
output.mkdir(parents=True,exist_ok=True)
o = 20037508.342789244
span = 2*o/(2**12)
x0 = -o + 2476*span
y1 = o - 1311*span
srs=osr.SpatialReference()
srs.ImportFromEPSG(3857)
for kind,bands in [("alpha",4),("nodata",3)]:
    path=str(output/(kind+".tif"))
    ds=gdal.GetDriverByName("GTiff").Create(path,32,32,bands,gdal.GDT_Byte)
    ds.SetProjection(srs.ExportToWkt())
    ds.SetGeoTransform((x0,span/32,0,y1,0,-span/32))
    for band,value,color in [(1,200,gdal.GCI_RedBand),(2,90,gdal.GCI_GreenBand),(3,50,gdal.GCI_BlueBand)]:
        a=np.full((32,32),value,np.uint8)
        b=ds.GetRasterBand(band)
        b.SetColorInterpretation(color)
        if kind=="nodata":
            a[:,:16]=0
            b.SetNoDataValue(0)
        b.WriteArray(a)
    if bands==4:
        a=np.full((32,32),255,np.uint8)
        a[:,:8]=0
        a[:,8:16]=128
        b=ds.GetRasterBand(4)
        b.SetColorInterpretation(gdal.GCI_AlphaBand)
        b.WriteArray(a)
    ds.FlushCache()
    ds=None
print("ORIGINAL_GDAL_ALPHA_NODATA_FIXTURES_OK")

# COG preserves original RGB(A) bytes/georeference; raster MBTiles uses a
# native z12 256px tile. This is original generated test data, not map imagery.
alpha=str(output/"alpha.tif")
cog=gdal.Translate(str(output/"alpha.cog.tif"),alpha,format="COG",
                   creationOptions=["COMPRESS=DEFLATE","BLOCKSIZE=128","OVERVIEWS=NONE"])
assert cog is not None
cog=None
src=gdal.Warp("",alpha,format="MEM",width=256,height=256,
              outputBounds=(x0,y1-span,x0+span,y1),dstSRS="EPSG:3857",resampleAlg="near")
assert src is not None
mb=gdal.Translate(str(output/"raster.mbtiles"),src,format="MBTILES",
                  creationOptions=["TILE_FORMAT=PNG","ZOOM_LEVEL_STRATEGY=LOWER"])
assert mb is not None
mb=None
src=None
mb=gdal.Open(str(output/"raster.mbtiles"),gdal.GA_ReadOnly)
assert mb is not None and mb.RasterCount in (3,4)
mb=None
print("ORIGINAL_COG_RASTER_MBTILES_FIXTURES_OK")
