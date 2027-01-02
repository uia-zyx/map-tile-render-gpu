"""Dense indexed line-only FlatGeobuf: original rows, streamed exact CPU raster."""
import hashlib
import json
import pathlib
import re
import subprocess
import sys
import tempfile

from metatile_http_smoke import Native, xyz, wms
from mounted_raster_mbtiles_http_smoke import rgba

COUNT=100_002
Z,X,Y=10,512,512
STYLE={'fill':[0,0,0,0],'stroke':[.15,.5,.9,.42],'width':1.4,'generalize':False}

def coords(i):
    x=.0003+(i%400)*.0007
    y=-.0003-(i//400)*.0009
    return [[x+j*.00008,y+(.00009 if j%2 else 0)] for j in range(7)]

def make(store):
    from osgeo import ogr,osr,gdal
    gdal.UseExceptions()
    for name in ('data','raster','vector'):
        (store/name).mkdir(parents=True,exist_ok=True)
    p=store/'vector'/'lines.fgb'
    ds=ogr.GetDriverByName('FlatGeobuf').CreateDataSource(str(p))
    s=osr.SpatialReference()
    s.ImportFromEPSG(4326)
    s.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    lyr=ds.CreateLayer('roads',s,ogr.wkbLineString,options=['SPATIAL_INDEX=YES'])
    lyr.CreateField(ogr.FieldDefn('kind',ogr.OFTString))
    for i in range(COUNT):
        geom=ogr.Geometry(ogr.wkbLineString)
        for x,y in coords(i):
            geom.AddPoint_2D(x,y)
        f=ogr.Feature(lyr.GetLayerDefn())
        f.SetField('kind','keep' if i==0 else 'route')
        f.SetGeometry(geom)
        assert lyr.CreateFeature(f)==0
    ds=None
    (store/'vector'/'one.geojson').write_text(json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','geometry':{'type':'LineString','coordinates':coords(0)},'properties':{'kind':'keep'}}]}))

def run(binary,work):
    store=work/'store'
    subprocess.run(['/usr/bin/python3',__file__,'--make',str(store)],check=True)
    fgb=store/'vector'/'lines.fgb'
    original=hashlib.sha256(fgb.read_bytes()).hexdigest()
    (work/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[]}))
    env={'MAP_SHARED_STORE_ROOT':str(store),'MAP_DISK_TILE_CACHE_MODE':'off','MAP_PROJECT_EDITABLE_SOURCE_ZOOM':'1','MAP_MVT_ENABLE':'1'}
    s=Native(binary,work,work/'server.log',work/'projects',env)
    try:
        def draft(path,f=None):
            d={'title':'Shared FlatGeobuf lines','sources':[{'kind':'asset','id':'source','path':path}],'nodes':[{'kind':'layer','id':'shape','source_id':'source','title':'Lines','style':STYLE,'visible':True,'opacity':1.,'min_zoom':0,'max_zoom':22}]}
            if f:d['nodes'][0]['filter']=f
            return d
        for name,path,f in [('lines','lines.fgb',None),('one','one.geojson',None),('filter','lines.fgb',{'op':'eq','column':'kind','value':'keep'})]:
            url='/api/projects/'+name
            s.json(url,{'title':name,'clone_configured':False},'POST')
            s.json(url,draft('store:vector/'+path,f),'PUT')
            assert s.json(url+'/assets')['assets']==[]
        q=xyz(['shape'],Z,X,Y)
        a=s.get('/api/projects/one'+q)[0]
        b=s.get('/api/projects/filter'+q)[0]
        assert rgba(a).getbbox() and rgba(a).tobytes()==rgba(b).tobytes()
        assert 'features=1 scanned_features=100002 vertices=7' in s.log.read_text(errors='replace')
        # More than 4M emitted vertices used to reject this ordinary layer,
        # even though all source line parts were available. Preserve source
        # receipt, alpha, order and all public raster route results.
        times=[]
        images=[]
        for dest in [q,f'/tiles/shape/{Z}/{X}/{Y}.png?renderer=cpu',wms(['shape'],Z,X,Y)]:
            before=s.log.read_text(errors='replace')
            raw,ms=s.get('/api/projects/lines'+dest)
            ev=s.log.read_text(errors='replace')[len(before):]
            assert 'features=100002 scanned_features=100002 vertices=700014' in ev,ev[-2000:]
            counts=re.findall(r'ordered_cpu_line_raster.*?vertices=(\d+)',ev)
            assert counts and max(map(int,counts))>4_000_000,ev[-2000:]
            assert rgba(raw).getbbox()
            images.append(raw)
            times.append(ms)
        assert all(rgba(raw).tobytes()==rgba(images[0]).tobytes() for raw in images)
        (work/'dense-lines-z10.png').write_bytes(images[0])
        status,_,data,_=s.call(f'/api/projects/lines/mvt/shape/{Z}/{X}/{Y}.pbf')
        assert status==422 and b'feature_budget' in data,(status,data[:300])
        assert hashlib.sha256(fgb.read_bytes()).hexdigest()==original
        assert not list((work/'projects').rglob('*.fgb'))
        metrics={'line_features':COUNT,'source_vertices':COUNT*7,'all_three_raster_routes_exact':True,'filtered_oracle_exact':True,'mvt_budget_explicit':True,'unchanged_original':True,'request_ms':times,'png_sha256':hashlib.sha256(images[0]).hexdigest()}
        print(json.dumps(metrics),flush=True)
        (work/'metrics.json').write_text(json.dumps(metrics,indent=2))
    finally:s.close()

if __name__=='__main__':
    if len(sys.argv)>1 and sys.argv[1]=='--make':
        make(pathlib.Path(sys.argv[2]))
    else:
        binary=pathlib.Path(sys.argv[1]).resolve()
        if len(sys.argv)>2:
            work=pathlib.Path(sys.argv[2]).resolve()
            work.mkdir(parents=True,exist_ok=True)
            run(binary,work)
        else:
            with tempfile.TemporaryDirectory() as work:
                run(binary,pathlib.Path(work))
