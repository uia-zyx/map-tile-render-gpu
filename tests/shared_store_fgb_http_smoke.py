"""Physical indexed FlatGeobuf: original geometry, reserved render windows, no copies."""
import hashlib,json,os,pathlib,subprocess,sys,tempfile
from urllib.parse import urlencode
try:
    from osgeo import ogr,osr,gdal
except ImportError:
    ogr=osr=gdal=None
from metatile_http_smoke import Native,xyz,wms
from mounted_raster_mbtiles_http_smoke import rgba

if gdal:gdal.UseExceptions()
Z,X,Y=15,16384,16384
POLYGONS=[[[.001,-.002],[.004,-.002],[.004,-.005],[.001,-.005],[.001,-.002]],[[.006,-.002],[.008,-.002],[.008,-.005],[.006,-.005],[.006,-.002]]]
STYLE={'fill':[.25,.7,.25,1],'stroke':[.05,.2,.05,1],'width':2,'generalize':False}

def dense_rings(count):
    for i in range(count):
        x=.0003+(i%150)*.00006;y=-.0003-(i//150)*.00006;d=.00004
        yield [[x,y],[x+d,y],[x+d,y-d],[x,y-d],[x,y]],('special' if i==0 else 'building')

def make(path, indexed=True, remote=0, epsg=4326, rings=None, dense=0):
    if gdal is None:
        subprocess.run(["/usr/bin/python3",__file__,"--fixture",str(path),json.dumps(dict(indexed=indexed,remote=remote,epsg=epsg,rings=rings,dense=dense))],check=True);return
    ds=ogr.GetDriverByName('FlatGeobuf').CreateDataSource(str(path));s=osr.SpatialReference();s.ImportFromEPSG(epsg);s.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    layer=ds.CreateLayer('data',s,ogr.wkbPolygon,options=['SPATIAL_INDEX=' + ('YES' if indexed else 'NO')]);layer.CreateField(ogr.FieldDefn('kind',ogr.OFTString))
    source=osr.SpatialReference();source.ImportFromEPSG(4326);source.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    transform=osr.CoordinateTransformation(source,s) if epsg!=4326 else None
    def write(ring,kind):
        g=ogr.CreateGeometryFromJson(json.dumps({'type':'Polygon','coordinates':[ring]}));f=ogr.Feature(layer.GetLayerDefn());f.SetField('kind',kind)
        if transform:assert g.Transform(transform)==0
        f.SetGeometry(g);assert layer.CreateFeature(f)==0
    for ring,kind in (list(zip(POLYGONS,['keep','other'])) if rings is None else rings):write(ring,kind)
    for ring,kind in dense_rings(dense):write(ring,kind)
    for i in range(remote):
        x=60+(i%500)*.0001;y=30+(i//500)*.0001;d=.00004
        write([[x,y],[x+d,y],[x+d,y+d],[x,y+d],[x,y]],'far')
    ds=None

def run(binary,work):
    store=work/'store';projects=work/'projects'
    for name in ('data','raster','vector'):(store/name).mkdir(parents=True,exist_ok=True)
    fgb=store/'vector'/'region.fgb';make(fgb,remote=100_000);assert fgb.stat().st_size>8*1024*1024
    make(store/'vector'/'unindexed.fgb',False);make(store/'vector'/'mercator.fgb',epsg=3857);(store/'vector'/'bad.fgb').write_bytes(b'fgb\x03fgb\x01broken')
    (store/'vector'/'unsafe.fgb').symlink_to(fgb)
    original=hashlib.sha256(fgb.read_bytes()).hexdigest()
    def geo(rings):return {'type':'FeatureCollection','features':[{'type':'Feature','geometry':{'type':'Polygon','coordinates':[r]},'properties':{'kind':k}} for r,k in rings]}
    for name,rings in [('oracle',list(zip(POLYGONS,['keep','other']))),('filtered',[(POLYGONS[0],'keep')]),('other',[(POLYGONS[1],'other')])]:
        (store/'vector'/(name+'.geojson')).write_text(json.dumps(geo(rings)))
    (work/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[]})); env={'MAP_SHARED_STORE_ROOT':str(store),'MAP_DISK_TILE_CACHE_MODE':'off','MAP_PROJECT_EDITABLE_SOURCE_ZOOM':'1','MAP_OBLIQUE_BACKEND':'cpu','MAP_MVT_ENABLE':'1'}
    if os.environ.get('RUSTMAP_BROWSE_BROWSER_DIST'):env['MAP_WEB_DIST']=os.environ['RUSTMAP_BROWSE_BROWSER_DIST']
    s=Native(binary,work,work/'server.log',projects,env)
    def draft(path,filter=None):
        result={'title':'Shared FGB','sources':[{'kind':'asset','id':'source','path':path}],'nodes':[{'kind':'layer','id':'shape','source_id':'source','title':'Polygons','style':STYLE,'visible':True,'opacity':1.,'min_zoom':0,'max_zoom':22}]}
        if filter:result['nodes'][0]['filter']=filter
        return result
    def add(name,path,filter=None):
        url='/api/projects/'+name;s.json(url,{'title':name,'clone_configured':False},'POST');s.json(url,draft(path,filter),'PUT');assert s.json(url+'/assets')['assets']==[]
    def tile(name):return s.get('/api/projects/'+name+xyz(['shape'],Z,X,Y))[0]
    try:
        listing=s.json('/api/store/browse?folder=vector');named={e['file']['name']:e['file'] for e in listing['entries']};assert named['region.fgb']['kind']=='flatgeobuf' and named['region.fgb']['ready'] and not named['region.fgb']['import_required'];assert 'unsafe.fgb' not in named
        for name,path in [('a','region.fgb'),('b','region.fgb'),('oracle','oracle.geojson'),('filtered','filtered.geojson'),('other','other.geojson'),('mercator','mercator.fgb')]:add(name,'store:vector/'+path)
        reference=tile('oracle');raw=tile('a');assert rgba(raw).getbbox() and rgba(raw).tobytes()==rgba(reference).tobytes();assert tile('b')==raw
        assert rgba(tile('mercator')).tobytes()==rgba(reference).tobytes()
        # More than 32 requests per worker, alternating files and CRS:
        # both workers must retire/restart without stale handles or rows.
        for i in range(68):
            if i%2:assert rgba(tile('mercator')).tobytes()==rgba(reference).tobytes()
            else:assert tile('b')==raw
        # A concurrent mixed-window batch uses both pool slots safely.
        import concurrent.futures
        def mixed(i):
            name='b' if i%2==0 else 'mercator'
            x=X+i%3
            return s.get('/api/projects/'+name+xyz(['shape'],Z,x,Y))[0]
        expected=[mixed(i) for i in range(6)]
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            assert list(pool.map(mixed,range(12)))==expected*2

        # Whole source polygons also drive the 3D mesh, not clipped MVT rings.
        for name,path in [('three-d-fgb','region.fgb'),('three-d-oracle','oracle.geojson')]:
            add(name,'store:vector/'+path);d=draft('store:vector/'+path);d['nodes'][0]['style']={**STYLE,'scene3d':{'role':'building','fixed_height_m':16,'source_detail':True,'color':[80,110,150]}};s.json('/api/projects/'+name,d,'PUT')
        q=f'/tiles3d/{Z}/{X}/{Y}.png?dem=off&quality=performance&tilt=45&azimuth=135&layers=shape'
        d1=s.get('/api/projects/three-d-fgb'+q)[0];d2=s.get('/api/projects/three-d-oracle'+q)[0];assert rgba(d1).tobytes()==rgba(d2).tobytes() and len(set(rgba(d1).getdata()))>1
        (work/'fgb-3d.png').write_bytes(d1)
        # Actual dense source-detail window crosses the old 20k row guard.
        # Full original geometry must match the independent GeoJSON oracle.
        dense_count=22500
        make(store/'vector'/'dense.fgb',rings=[],dense=dense_count)
        dense_geo=store/'vector'/'dense.geojson'
        dense_geo.write_text(json.dumps(geo(list(dense_rings(dense_count))),separators=(',',':')))
        assert dense_geo.stat().st_size < 8*1024*1024
        for name,path in [('dense-fgb','dense.fgb'),('dense-oracle','dense.geojson')]:
            add(name,'store:vector/'+path);d=draft('store:vector/'+path)
            d['nodes'][0]['style']={**STYLE,'scene3d':{'role':'building','fixed_height_m':4,'source_detail':True,'color':[80,110,150]}}
            s.json('/api/projects/'+name,d,'PUT')
        dense_png=s.get('/api/projects/dense-fgb'+q)[0]
        dense_reference=s.get('/api/projects/dense-oracle'+q)[0]
        assert rgba(dense_png).tobytes()==rgba(dense_reference).tobytes()
        assert 'features=22500 scanned_features=22500' in s.log.read_text(errors='replace')
        (work/'fgb-3d-dense.png').write_bytes(dense_png)
        # PNG render-only now retries the typed bounded-decoder failure
        # under physical RAM admission. Both composite and single layer
        # entrypoints are independent of the MVT/JSON inspection contract.
        def single(name,z=Z,x=X,y=Y):
            return s.get(f'/api/projects/{name}/tiles/shape/{z}/{x}/{y}.png?renderer=cpu')[0]
        def mvt(name,z=Z,x=X,y=Y):
            return s.call(f'/api/projects/{name}/mvt/shape/{z}/{x}/{y}.pbf')
        for z,x,y in [(Z,X,Y),(10,512,512)]:
            before=s.log.read_text(errors='replace').count('features=22500 scanned_features=22500')
            painted=s.get('/api/projects/dense-fgb'+xyz(['shape'],z,x,y))[0]
            painted_oracle=s.get('/api/projects/dense-oracle'+xyz(['shape'],z,x,y))[0]
            assert rgba(painted).getbbox() and rgba(painted).tobytes()==rgba(painted_oracle).tobytes(),z
            assert rgba(single('dense-fgb',z,x,y)).tobytes()==rgba(single('dense-oracle',z,x,y)).tobytes(),z
            assert rgba(s.get('/api/projects/dense-fgb'+wms(['shape'],z,x,y))[0]).tobytes()==rgba(s.get('/api/projects/dense-oracle'+wms(['shape'],z,x,y))[0]).tobytes(),z
            assert s.log.read_text(errors='replace').count('features=22500 scanned_features=22500')>before
            (work/f'fgb-2d-dense-z{z}.png').write_bytes(painted)
        status,_,body,_=mvt('dense-fgb');assert status==422 and b'feature_budget' in body,(status,body[:300])
        assert mvt('b')[0]==200
        assert s.get('/api/projects/dense-fgb'+q)[0]==dense_png
        # At z10 the very same originals remain in the source stream;
        # subpixel buildings are not enlarged to fabricate visibility.
        q10=q.replace(f'/{Z}/{X}/{Y}.png','/10/512/512.png')
        low=s.get('/api/projects/dense-fgb'+q10)[0]
        assert rgba(low).tobytes()==rgba(s.get('/api/projects/dense-oracle'+q10)[0]).tobytes()
        (work/'fgb-3d-dense-z10.png').write_bytes(low)
        # Filtering after reading over 20k rows must not silently stop at
        # the previous limit. Only the single special building is retained.
        (store/'vector'/'dense-special.geojson').write_text(json.dumps(geo([next(dense_rings(1))]),separators=(',',':')))
        add('dense-special','store:vector/dense-special.geojson')
        d=draft('store:vector/dense-special.geojson')
        d['nodes'][0]['style']={**STYLE,'scene3d':{'role':'building','fixed_height_m':4,'source_detail':True,'color':[80,110,150]}}
        s.json('/api/projects/dense-special',d,'PUT')
        d=draft('store:vector/dense.fgb',{'op':'eq','column':'kind','value':'special'})
        d['nodes'][0]['style']={**STYLE,'scene3d':{'role':'building','fixed_height_m':4,'source_detail':True,'color':[80,110,150]}}
        s.json('/api/projects/dense-fgb',d,'PUT')
        assert rgba(s.get('/api/projects/dense-fgb'+q)[0]).tobytes()==rgba(s.get('/api/projects/dense-special'+q)[0]).tobytes()
        assert 'features=1 scanned_features=22500' in s.log.read_text(errors='replace')
        assert rgba(tile('dense-fgb')).tobytes()==rgba(tile('dense-special')).tobytes()
        # Author-selected 2D feature zoom must also survive streaming
        # with all 22,500 physical records scanned but just one retained.
        zd=draft('store:vector/dense.fgb')
        zd['nodes'][0]['style']={**STYLE,'feature_zoom':{'field':'kind','default_range':[17,22],'categories':{'special':[0,22]}}}
        s.json('/api/projects/dense-fgb',zd,'PUT')
        before=s.log.read_text(errors='replace').count('features=1 scanned_features=22500')
        for z,x,y in [(Z,X,Y),(10,512,512)]:
            assert rgba(s.get('/api/projects/dense-fgb'+xyz(['shape'],z,x,y))[0]).tobytes()==rgba(s.get('/api/projects/dense-special'+xyz(['shape'],z,x,y))[0]).tobytes()
        assert s.log.read_text(errors='replace').count('features=1 scanned_features=22500')>=before+2

        assert rgba(s.get('/api/projects/a'+wms(['shape'],Z,X,Y))[0]).tobytes()==rgba(s.get('/api/projects/oracle'+wms(['shape'],Z,X,Y))[0]).tobytes()
        sel={'op':'eq','column':'kind','value':'keep'};s.json('/api/projects/a',draft('store:vector/region.fgb',sel),'PUT');assert rgba(tile('a')).tobytes()==rgba(tile('filtered')).tobytes() and tile('b')==raw
        # The complete world-index window scans all 100,002 features.
        # The saved filter keeps one original polygon, not the first 20k.
        before=s.log.read_text(errors='replace').count('features=1 scanned_features=100002')
        wide=s.get('/api/projects/a'+xyz(['shape'],0,0,0))[0]
        assert rgba(wide).tobytes()==rgba(s.get('/api/projects/filtered'+xyz(['shape'],0,0,0))[0]).tobytes()
        assert s.log.read_text(errors='replace').count('features=1 scanned_features=100002')>before
        # No aggregate ordered mesh cap on the CPU. The same 100,002
        # originals now paint one multisample buffer in ordered chunks.
        # All three public raster routes must return the same untruncated result.
        import re
        log_before=s.log.read_text(errors='replace')
        world=s.get('/api/projects/b'+xyz(['shape'],0,0,0))[0]
        assert rgba(world).getbbox()
        assert rgba(world).tobytes()==rgba(single('b',0,0,0)).tobytes()
        assert rgba(world).tobytes()==rgba(s.get('/api/projects/b'+wms(['shape'],0,0,0))[0]).tobytes()
        log_new=s.log.read_text(errors='replace')[len(log_before):]
        assert 'features=100002 scanned_features=100002' in log_new
        counts=re.findall(r'ordered_cpu_polygon_raster.*?vertices=(\d+)',log_new)
        assert counts and max(map(int,counts))>8_000_000,log_new[-2000:]
        (work/'fgb-world-complete.png').write_bytes(world)
        for bad in ['bad.fgb','unindexed.fgb','unsafe.fgb']:
            status,_,body,_=s.call('/api/projects/a',draft('store:vector/'+bad),'PUT');assert status>=400,(bad,status,body[:300])
        assert rgba(tile('a')).tobytes()==rgba(tile('filtered')).tobytes()
        # Whole-world MVT keeps its bounded JSON decoder. Never return
        # a silently truncated vector packet or affect the later PNG.
        status,_,body,_=mvt('b',0,0,0);assert status==422 and b'feature_budget' in body,(status,body[:300])
        # Budget failure discards that worker; a later request must be complete.
        assert tile('b')==raw and rgba(tile('mercator')).tobytes()==rgba(reference).tobytes()
        # Upload the small indexed original without conversion or copies.
        data=(store/'vector'/'mercator.fgb').read_bytes();url='/api/store/files?'+urlencode({'name':'uploaded.fgb'});upload=s.json(url,method='POST',raw=data,content_type='application/octet-stream');assert upload['ready'] and upload['sha256']==hashlib.sha256(data).hexdigest();assert (store/upload['path'][6:]).read_bytes()==data
        add('uploaded',upload['path']);assert rgba(tile('uploaded')).tobytes()==rgba(reference).tobytes()
        assert not list(projects.rglob('*.fgb')) and hashlib.sha256(fgb.read_bytes()).hexdigest()==original
        # Replace with a valid indexed subset, preserving old mtime, then
        # restore exact original. The shared revision must change both projects.
        backup=store/'vector'/'retained.fgb';replacement=store/'vector'/'replacement.fgb';before=fgb.stat();make(replacement,rings=[(POLYGONS[1],'other')]);fgb.rename(backup);replacement.rename(fgb);os.utime(fgb,ns=(before.st_atime_ns,before.st_mtime_ns))
        try:
            assert rgba(tile('b')).tobytes()==rgba(tile('other')).tobytes() and tile('b')!=raw
            assert not rgba(tile('a')).getbbox()
        finally:backup.replace(fgb)
        assert tile('b')==raw and rgba(tile('a')).tobytes()==rgba(tile('filtered')).tobytes()
        if os.environ.get('RUSTMAP_BROWSE_BROWSER_DIST'):
            from playwright.sync_api import sync_playwright,expect
            s.json('/api/projects/browser',{'title':'Shared FlatGeobuf UI','clone_configured':False},'POST')
            with sync_playwright() as pw:
                browser=pw.chromium.launch(executable_path=os.environ.get('CHROME_PATH','/usr/bin/chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--disable-webgl','--disable-webgl2'])
                p=browser.new_page(viewport={'width':390,'height':844});errors=[];p.on('pageerror',lambda e:errors.append(str(e)));p.goto(s.base+'/studio?project=browser&lang=ru&workspace=data');e=p.get_by_role('region',name='Хранилище файлов');e.get_by_role('textbox',name='Поиск файлов').fill('region.fgb');e.get_by_role('button',name='region.fgb',exact=False).click();expect(e.get_by_role('button',name='Добавить в проект')).to_be_enabled();p.screenshot(path=str(work/'fgb-selected.png'));e.get_by_role('button',name='Добавить в проект').click();p.wait_for_function("()=>document.body.textContent.includes('Изменения сохранены.')");expect(e.locator('.store-selection')).to_contain_text('Подключён к проекту');active=s.json('/api/projects/browser')['active'];assert active['sources'][0]['path']=='store:vector/region.fgb';assert not errors and p.evaluate('document.documentElement.scrollWidth <= innerWidth+1');p.screenshot(path=str(work/'fgb-linked.png'));browser.close()
    finally:s.close()
    s=Native(binary,work,work/'restart.log',projects,env)
    try:assert tile('b')==raw
    finally:s.close()
    metrics={'source_bytes':fgb.stat().st_size,'source_feature_count':100002,'same_original':True,'oracle_pixels_exact':True,'typed_filter_isolated':True,'wms_exact':True,'web_mercator_exact':True,'world_mvt_budget_explicit':True,'dense_2d_exact':True,'dense_2d_z10_exact':True,'dense_2d_single_wms_exact':True,'dense_2d_filter_zoom_exact':True,'wide_100002_filter_exact':True,'wide_100002_ordered_cpu_exact_routes':True,'3d_pixels_exact':True,'dense_3d_count':dense_count,'dense_3d_oracle_exact':True,'dense_z10_oracle_exact':True,'dense_3d_filter_exact':True,'replacement_both_projects':True,'png_sha256':hashlib.sha256(raw).hexdigest()};print(json.dumps(metrics));(work/'metrics.json').write_text(json.dumps(metrics,indent=2))
if __name__=='__main__':
    if len(sys.argv)>1 and sys.argv[1]=='--fixture':
        assert gdal is not None;make(pathlib.Path(sys.argv[2]),**json.loads(sys.argv[3]));sys.exit(0)
    binary=pathlib.Path(sys.argv[1]).resolve()
    if len(sys.argv)>2:
        work=pathlib.Path(sys.argv[2]).resolve();work.mkdir(parents=True,exist_ok=True);run(binary,work)
    else:
        with tempfile.TemporaryDirectory() as work:run(binary,pathlib.Path(work))
