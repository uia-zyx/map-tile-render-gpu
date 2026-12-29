"""HTTP test using GDAL CLI, run against a server configured with make-fixtures mode.
  python tests/terrain_smoke.py --make-fixtures /tmp/terrain-data
  MAP_DEM_CONFIG=/tmp/terrain-data/registry.json MAP_RENDERER=cpu MAP_BIND=127.0.0.1:4288 target/debug/map-tile-render-gpu
  python tests/terrain_smoke.py http://127.0.0.1:4288
"""
import io, json, math, sys, tempfile, subprocess, urllib.request, urllib.error
from PIL import Image
from pathlib import Path

def run(*args):
    return subprocess.check_output(args, stderr=subprocess.STDOUT)

def fixtures(root):
    root.mkdir(parents=True, exist_ok=True)
    # 41x41 local metre grid with two clean extrema and a taller feature beside nodata.
    n=41; values=[]
    for y in range(n):
        row=[]
        for x in range(n):
            peak=max(0, 40-5*math.hypot(x-10,y-10))
            pit=max(0, 32-4*math.hypot(x-29,y-29))
            edge=max(0, 64-9*math.hypot(x-5,y-34))
            row.append(-9999 if (x==4 and y==34) else 100+peak-pit+edge)
        values.append(row)
    asc=root/'fixture.asc'
    asc.write_text('ncols 41\nnrows 41\nxllcorner 370000\nyllcorner 4840000\ncellsize 10\nNODATA_value -9999\n'+'\n'.join(' '.join(map(str,row)) for row in values))
    run('gdal_translate','-q','-of','GTiff','-a_srs','EPSG:32632',str(asc),str(root/'fixture.tif'))
    # A legitimate 1M-cell metric DEM: decimal geotransform and varying
    # Float32 values reveal the old XYZ text budget rejection. The gentle
    # ramp keeps contour crossing/output limits small and intentional.
    n=1000
    million=root/'million.asc'
    with million.open('w') as f:
        f.write(f'ncols {n}\nnrows {n}\nxllcorner 370000.12345\nyllcorner 4840000.78901\ncellsize 12.5\nNODATA_value -9999\n')
        for y in range(n):
            f.write(' '.join('-9999' if x<5 and y<5 else f'{100+x/13.7+y/23.1:.6f}' for x in range(n))+'\n')
    run('gdal_translate','-q','-of','GTiff','-ot','Float32','-a_srs','EPSG:32632',str(million),str(root/'million.tif'))
    million.unlink()
    registry=[{'id':'synthetic','title':'Synthetic DEM test','path':'fixture.tif','target_epsg':32632},
              {'id':'million-cells','title':'Million-cell DEM test','path':'million.tif','target_epsg':32632}]
    (root/'registry.json').write_text(json.dumps(registry))

def get(url,path,body=None):
    req=urllib.request.Request(url+path,data=None if body is None else json.dumps(body).encode(),headers={'Content-Type':'application/json'})
    try:
        with urllib.request.urlopen(req,timeout=70) as r:return r.status,r.headers,r.read()
    except urllib.error.HTTPError as e:return e.code,e.headers,e.read()

def test(url):
    status,_,data=get(url,'/terrain/status')
    assert status==200 and json.loads(data)['download_only']
    assert json.loads(data)['preview_tools']==['hillshade','contours']
    def derive(tool,**kwargs):
        status,headers,data=get(url,'/terrain/derive',dict(dem_id='synthetic',tool=tool,**kwargs))
        assert status==200,(tool,status,data[:500]);assert 'attachment' in headers['Content-Disposition'];return data
    contours=json.loads(derive('contours',interval_m=10,offset_m=5))
    assert contours['features'] and all(abs((f['properties']['ELEV']-5)%10)<1e-6 for f in contours['features'])
    assert all(f['geometry']['type'] in ('LineString','MultiLineString') for f in contours['features'])
    elevations={f['properties']['ELEV'] for f in contours['features']}
    assert 135 in elevations and 75 in elevations, elevations
    coords=contours['features'][0]['geometry']['coordinates'][0]
    if isinstance(coords[0],list):coords=coords[0]
    assert 7<coords[0]<10 and 43<coords[1]<45,coords
    spots=json.loads(derive('spots',neighborhood=2,prominence_m=2,spacing_cells=5))
    props=[f['properties'] for f in spots['features']]
    assert any(p['kind']=='peak' and abs(p['ELEV']-140)<0.001 for p in props),props
    assert any(p['kind']=='pit' and abs(p['ELEV']-68)<0.001 for p in props),props
    assert not any(p['ELEV']>150 for p in props),props # highest feature adjacent to nodata not emitted
    # True output rasters, known CRS and dimensions. Interior slope near hill is nonzero.
    for tool in ('hillshade','slope','aspect','color_relief','tri'):
        data=derive(tool)
        with tempfile.TemporaryDirectory() as tmp:
            path=Path(tmp)/'r.tif';path.write_bytes(data)
            meta=json.loads(run('gdalinfo','-json',str(path)))
            assert meta['driverShortName']=='GTiff' and meta['size']==[41,41] and '32632' in meta['coordinateSystem']['wkt'],tool
            if tool=='color_relief': assert len(meta['bands'])==4 and meta['bands'][-1]['colorInterpretation']=='Alpha'
            else: assert len(meta['bands'])==1 and 'noDataValue' in meta['bands'][0],tool
            value=float(run('gdallocationinfo','-valonly','-b','1',str(path),'12','10').decode().strip())
            print(tool, value, len(data))
            if tool in ('slope','tri'):assert value>0
    # Different illumination must actually change GeoTIFF samples, not merely metadata.
    shades=[]
    for azimuth in (0,180):
        data=derive('hillshade',hillshade={'mode':'regular','algorithm':'horn','azimuth':azimuth,'altitude':30,'z_factor':2,'scale':1,'compute_edges':True})
        with tempfile.TemporaryDirectory() as tmp:
            path=Path(tmp)/'shade.tif';path.write_bytes(data)
            shades.append(run('gdallocationinfo','-valonly','-b','1',str(path),'10','12'))
    assert shades[0]!=shades[1],shades
    # PNG preview has precise EPSG:3857 extent, real relief, transparent
    # NoData/border, and no opaque gray pixels on the underlying map.
    previews=[]
    for azimuth in (0,180):
        body=dict(dem_id='synthetic',tool='hillshade',hillshade={
            'mode':'regular','algorithm':'horn','azimuth':azimuth,
            'altitude':45,'z_factor':2,'scale':1,'compute_edges':False})
        code,headers,data=get(url,'/terrain/preview',body)
        assert code==200 and headers['Content-Type']=='image/png',(code,data[:200])
        assert headers['Cache-Control']=='no-store' and 'Content-Disposition' not in headers
        extent=json.loads(headers['X-Map-Extent'])
        assert len(extent)==4 and 822000<extent[0]<823000 and 5419000<extent[1]<5421000,extent
        assert extent[0]<extent[2] and extent[1]<extent[3]
        image=Image.open(io.BytesIO(data)).convert('RGBA')
        assert image.size==(41,41)
        pixels=list(image.getdata())
        assert any(p[3]==0 for p in pixels)
        assert any(p[0]==0 and p[3]>0 for p in pixels)
        assert any(p[0]==255 and p[3]>0 for p in pixels)
        assert max(p[3] for p in pixels)<=190
        assert image.getpixel((0,0))[3]==0
        previews.append(image)
    assert previews[0].tobytes()!=previews[1].tobytes()
    code,headers,data=get(url,'/terrain/preview',{'dem_id':'synthetic','tool':'contours','interval_m':5,'index_every':3})
    assert code==200 and headers.get_content_type()=='application/geo+json'
    assert not headers.get('Content-Disposition')
    lines=json.loads(data)['features']
    assert lines and all(f['properties']['index']==(round(f['properties']['ELEV']/5)%3==0) for f in lines)
    assert any(f['properties']['index'] for f in lines) and any(not f['properties']['index'] for f in lines)
    for body,expected in [
        ({'dem_id':'synthetic','tool':'slope'},422),
        ({'dem_id':'unknown','tool':'hillshade'},404),
        ({'dem_id':'synthetic','tool':'hillshade','hillshade':{'mode':'igor','altitude':35}},422),
    ]:
        code,_,data=get(url,'/terrain/preview',body)
        assert code==expected,(body,code,data)
    for body,expected in [
        ({'dem_id':'../../etc/passwd','tool':'hillshade'},422),
        ({'dem_id':'unknown','tool':'hillshade'},404),
        ({'dem_id':'synthetic','tool':'contours','interval_m':0},422),
        ({'dem_id':'synthetic','tool':'spots','neighborhood':99},422),
        ({'dem_id':'synthetic','tool':'hillshade','path':'/etc/passwd'},422),
        ({'dem_id':'synthetic','tool':'hillshade','hillshade':{'mode':'igor','altitude':35}},422),
        ({'dem_id':'synthetic','tool':'hillshade','hillshade':{'mode':'multidirectional','azimuth':35}},422),
        ({'dem_id':'synthetic','tool':'slope','hillshade':{'mode':'regular'}},422),
    ]:
        code,_,data=get(url,'/terrain/derive',body)
        assert code==expected,(body,code,data)
    # Exact same public derive endpoint, no bypass or relaxed request limit.
    code,headers,data=get(url,'/terrain/derive',{'dem_id':'million-cells','tool':'contours','interval_m':20})
    assert code==200 and headers.get_content_type()=='application/geo+json',(code,data[:400])
    large=json.loads(data)['features']
    assert large and all(abs(f['properties']['ELEV']%20)<1e-6 for f in large),len(large)
    code,headers,data=get(url,'/terrain/derive',{'dem_id':'million-cells','tool':'slope'})
    assert code==200 and headers.get_content_type()=='image/tiff',(code,data[:400])
    with tempfile.TemporaryDirectory() as tmp:
        path=Path(tmp)/'million-slope.tif';path.write_bytes(data)
        meta=json.loads(run('gdalinfo','-json',str(path)))
        assert meta['size']==[1000,1000] and '32632' in meta['coordinateSystem']['wkt'] and 'noDataValue' in meta['bands'][0],meta['size']
        slope=float(run('gdallocationinfo','-valonly','-b','1',str(path),'500','500').decode().strip())
        assert 0<slope<5,slope
        corner=Path(tmp)/'corner.xyz'
        run('gdal_translate','-q','-srcwin','0','0','1','1','-of','XYZ',str(path),str(corner))
        missing=float(corner.read_text().split()[2])
        assert missing==meta['bands'][0]['noDataValue'],(missing,meta['bands'][0]['noDataValue'])
    print('TERRAIN_MILLION_CELL_HTTP_OK',len(large),'contours', '1000x1000 slope',slope,'NoData',missing)
    print('contours',len(contours['features']),sorted(elevations),'spots',props,'PASS')

if __name__=='__main__':
    if len(sys.argv)>2 and sys.argv[1]=='--make-fixtures':fixtures(Path(sys.argv[2]))
    else:test(sys.argv[1])
