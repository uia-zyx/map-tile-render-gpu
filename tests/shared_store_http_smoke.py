"""Native operator shared store, two projects, no duplicate payloads or stale PNGs.
Run: /usr/bin/python3 tests/shared_store_http_smoke.py BIN OUT
"""
import hashlib,json,os,socket,subprocess,sys,time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import Request,urlopen
from urllib.error import HTTPError

binary,out=(Path(p).resolve() for p in sys.argv[1:3]);out.mkdir(parents=True,exist_ok=True)
store=out/'store';projects=out/'projects'
for name in ['data','vector','raster','projects','cache','generations']:(store/name).mkdir(parents=True,exist_ok=True)
def write(p,v):p.write_text(json.dumps(v),encoding='utf-8')
def dataset(east=.01):return {'type':'FeatureCollection','features':[{'type':'Feature','properties':{'height':8},'geometry':{'type':'Polygon','coordinates':[[[0,-.01],[east,-.01],[east,.0],[0,.0],[0,-.01]]]}}]}
geo=store/'vector'/'buildings.geojson';write(geo,dataset());write(out/'base.geojson',dataset())
write(store/'projects'/'secret.geojson',dataset());write(store/'cache'/'secret.geojson',dataset())
(store/'vector'/'escape.geojson').symlink_to(store/'projects'/'secret.geojson')
(store/'vector'/'region.osm.pbf').write_bytes(b'not a rendered tile')
subprocess.run(['gdal_create','-q','-of','GTiff','-ot','Float32','-outsize','128','128','-burn','100','-a_srs','EPSG:4326','-a_ullr','-.05','.05','.05','-.05',str(store/'raster'/'dem.tif')],check=True)
subprocess.run(['gdal_create','-q','-of','GTiff','-ot','Byte','-bands','3','-outsize','128','128','-burn','40','-burn','80','-burn','120','-a_srs','EPSG:4326','-a_ullr','-.05','.05','.05','-.05',str(store/'raster'/'ortho.tif')],check=True)
write(out/'config.json',{'renderer':'cpu','layers':[{'id':'base','title':'base','kind':'geojson','path':'base.geojson','style':{'fill':[.5,.5,.5,1]}}]})
with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
env.update(MAP_CONFIG=str(out/'config.json'),MAP_PROJECTS_DIR=str(projects),MAP_SHARED_STORE_ROOT=str(store),MAP_RENDERER='cpu',MAP_OBLIQUE_BACKEND='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_AI_ENABLE='0',MAP_LOG_LEVEL='debug',MAP_DISK_TILE_CACHE_MODE='off')
if os.environ.get('RUSTMAP_BROWSE_BROWSER_DIST'):env['MAP_WEB_DIST']=os.environ['RUSTMAP_BROWSE_BROWSER_DIST']
results={}
def call(path,method='GET',payload=None,expected=200):
    body=json.dumps(payload).encode() if payload is not None else None
    try:
        req=Request(base+path,data=body,headers={'Content-Type':'application/json'} if body else {},method=method)
        with urlopen(req,timeout=60) as r:status,content,headers=r.status,r.read(),dict(r.headers)
    except HTTPError as e:status,content,headers=e.code,e.read(),dict(e.headers)
    assert status==expected,(path,status,content[:1200]);return content,headers

def start(public=False):
    e=env.copy()
    if public:e.update(MAP_PUBLIC_VIEWER='1',MAP_PROJECTS_DIR='')
    log=(out/('public.log' if public else 'server.log')).open('wb')
    p=subprocess.Popen([str(binary)],cwd=out,env=e,stdout=log,stderr=subprocess.STDOUT);log.close()
    for _ in range(300):
        assert p.poll() is None,'server exited'
        try:call('/healthz');return p
        except OSError:pass
        time.sleep(.1)
    raise AssertionError('renderer not ready')

def stop(p):p.terminate();p.wait(timeout=10)
p=start()
try:
    files=[];cursor=None
    while True:
        query={'limit':2};query.update({'after':cursor} if cursor else {})
        raw,h=call('/api/store/files?'+urlencode(query));v=json.loads(raw);files+=v['files'];cursor=v['next_cursor']
        assert h.get('cache-control',h.get('Cache-Control'))=='no-store',h
        if cursor is None:break
    assert len(files)==4 and len({f['path'] for f in files})==4,files
    assert all(f['ready'] for f in files if f['kind']!='osm_pbf')
    assert any(not f['ready'] and f['import_required'] for f in files if f['kind']=='osm_pbf')
    # New folder-first endpoint only returns one page; it never includes
    # private namespaces and supports a case-insensitive global search.
    def browse(**query):return json.loads(call('/api/store/browse?'+urlencode(query))[0])
    root_page=browse();assert [r['name'] for r in root_page['entries']]==['data','raster','vector'],root_page
    assert root_page['total']==3
    vector=browse(folder='vector',limit=1);assert vector['total']==2 and vector['entries'][0]['file']['name']=='buildings.geojson',vector
    tail=browse(folder='vector',limit=1,after=vector['next_cursor']);assert tail['entries'][0]['file']['name']=='region.osm.pbf' and tail['next_cursor'] is None,tail
    assert browse(q='ORTHO',folder='vector')['entries'][0]['file']['name']=='ortho.tif'
    call('/api/store/browse?'+urlencode({'folder':'../projects'}),expected=400)
    call('/api/store/browse?'+urlencode({'folder':'projects'}),expected=400)
    call('/api/store/browse?'+urlencode({'folder':'vector/missing'}),expected=404)
    results['catalog']=files
    srcs=[{'kind':'asset','id':'buildings','path':'store:vector/buildings.geojson'},{'kind':'asset','id':'ortho','path':'store:raster/ortho.tif'}]
    nodes=[{'kind':'layer','id':'building-layer','source_id':'buildings','title':'Buildings','style':{'fill':[.7,.3,.2,1],'scene3d':{'role':'building','fixed_height_m':8,'source_detail':True}}},{'kind':'layer','id':'photo','source_id':'ortho','title':'Ortho','style':{}}]
    dem={'path':'store:raster/dem.tif','units':'metres','surface_kind':'dtm'}
    draft={'title':'Shared','sources':srcs,'nodes':nodes,'shared_dem':dem}
    for name in ['a','b']:
        call('/api/projects/'+name,'POST',{'title':name,'clone_configured':False})
        call('/api/projects/'+name,'PUT',draft)
        active=json.loads(call('/api/projects/'+name)[0])['active'];assert active['sources']==srcs and active['shared_dem']==dem,active
        assert json.loads(call('/api/projects/'+name+'/assets')[0])['assets']==[]
    bad=json.loads(json.dumps(draft));bad['sources'][0]['path']='store:vector/escape.geojson';call('/api/projects/a','PUT',bad,expected=400)
    bad['sources'][0]['path']='store:vector/region.osm.pbf';call('/api/projects/a','PUT',bad,expected=400)
    bad=json.loads(json.dumps(draft));bad['shared_dem']['path']='store:raster/ortho.tif';call('/api/projects/a','PUT',bad,expected=422)
    assert not list(projects.rglob('*.tif')) and not list(projects.rglob('*.geojson'))
    def tile(name):return call(f'/api/projects/{name}/tiles/building-layer/15/16384/16384.png?renderer=cpu')[0]
    def photo(name):return call(f'/api/projects/{name}/tiles/photo/15/16384/16384.png?renderer=cpu')[0]
    t0=tile('a');assert t0==tile('b');r0=photo('a');assert r0==photo('b')
    results['same_png_sha256']=hashlib.sha256(t0).hexdigest();results['same_raster_sha256']=hashlib.sha256(r0).hexdigest()
    for name in ['a','b']:
        raw,h=call(f'/api/projects/{name}/tiles3d/15/16384/16384.png?tilt=0&quality=performance&layers=building-layer')
        lower={k.lower():v for k,v in h.items()};assert lower['x-map-3d-terrain']=='dem' and lower['x-map-3d-terrain-surface']=='dtm',lower
        results['3d_'+name]=hashlib.sha256(raw).hexdigest()
    assert results['3d_a']==results['3d_b']
    new=store/'vector'/'new.geojson';write(new,dataset(.0002));new.replace(geo)
    t1=tile('a');assert t1==tile('b') and t1!=t0
    results['replacement_sha256']=hashlib.sha256(t1).hexdigest()
    # A shared numeric source can also be rendered as an editable 2D layer.
    # Write a non-flat physical DEM rather than compare two blank outputs.
    import math,io,shutil
    from PIL import Image
    dem_path=store/'raster'/'dem.tif'
    def elevation_file(shift):
        temp=out/'elevation-replacement.tif'
        xyz=out/'elevation-grid.xyz'
        with xyz.open('w') as stream:
            for y in range(128):
                for x in range(128):
                    height=190+100*math.sin((x+shift)/5)+130*math.cos((y-shift)/7)+x*1.6
                    stream.write(f'{-.05+(x+.5)*.1/128:.12f} {.05-(y+.5)*.1/128:.12f} {height:.8f}\n')
        subprocess.run(['gdal_translate','-q','-if','XYZ','-of','GTiff','-ot','Float32','-a_srs','EPSG:4326',str(xyz),str(temp)],check=True)
        temp.replace(dem_path);xyz.unlink()
    elevation_file(0)
    shade={'kind':'layer','id':'shade','source_id':'shared-elevation','title':'Shared shade','style':{},'hillshade':{'mode':'regular','azimuth':45,'altitude':35}}
    shading=json.loads(json.dumps(draft));shading['sources'].append({'kind':'asset','id':'shared-elevation','path':dem['path'],'elevation':dem});shading['nodes'].append(shade)
    for name in ['a','b']:call('/api/projects/'+name,'PUT',shading)
    def hill(name):return call(f'/api/projects/{name}/tiles/shade/15/16384/16384.png?renderer=cpu')[0]
    def pixels(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
    h0=hill('a');assert h0==hill('b') and len(set(pixels(h0).getdata()))>20
    results['shared_hillshade_sha256']=hashlib.sha256(h0).hexdigest()
    # Identical tile window is delivered by the shared XYZ and WMS routes.
    world=20037508.342789244; span=2*world/2**15
    wms='/api/projects/a/wms?'+urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=f'0,{-span},{span},0',WIDTH=256,HEIGHT=256,LAYERS='shade',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu'))
    assert pixels(h0).tobytes()==pixels(call(wms)[0]).tobytes()
    # A different sun direction changes the actual PNG, not merely a label.
    changed=json.loads(json.dumps(shading));changed['nodes'][-1]['hillshade']['azimuth']=225
    call('/api/projects/a','PUT',changed);h1=hill('a');assert h1!=h0 and hill('b')==h0
    results['hillshade_azimuth_sha256']=hashlib.sha256(h1).hexdigest()
    # 2D stays independent of 3D terrain selection, with no copied asset.
    changed['shared_dem']=None;call('/api/projects/a','PUT',changed);assert hill('a')==h1
    bad=json.loads(json.dumps(shading));bad['sources'][-1]['elevation']['path']='store:raster/ortho.tif';call('/api/projects/a','PUT',bad,expected=400)
    bad['sources'][-1]['path']='store:raster/ortho.tif';call('/api/projects/a','PUT',bad,expected=422)
    # Replacing the underlying file must invalidate both independently scoped caches.
    elevation_file(9);h2=hill('a');assert h2!=h1 and hill('b')!=h0
    results['hillshade_replacement_sha256']=hashlib.sha256(h2).hexdigest()
    # Invalid replacement is rejected even when the previous project was cached.
    tmp=out/'rgb-replacement.tif';shutil.copyfile(store/'raster'/'ortho.tif',tmp);tmp.replace(dem_path)
    call('/api/projects/a/tiles/shade/15/16384/16384.png?renderer=cpu',expected=422)
    elevation_file(9);assert hill('a')==h2
    assert not list(projects.rglob('*.tif')) and not list(projects.rglob('*.geojson'))
    # Restoring the file and restarting the server keeps 2D source semantics.
    stop(p);p=start();assert hill('a')==h2
    (out/'hillshade-before.png').write_bytes(h0);(out/'hillshade-sun.png').write_bytes(h1);(out/'hillshade-replaced.png').write_bytes(h2)
    assert not list(projects.rglob('*.tif')) and not list(projects.rglob('*.geojson'))
    # Real >100k on-disk filenames, not a precomputed fake API response.
    # The temporary directory is owned by this smoke test and removed after
    # the check. Empty files intentionally test catalog, not parsing geometry.
    import tempfile
    with tempfile.TemporaryDirectory(prefix='archive-',dir=store/'data') as directory:
        folder='data/'+Path(directory).name
        for i in range(100_005):
            (Path(directory)/f'item-{i:06}.geojson').touch()
        started=time.monotonic();first=browse(folder=folder);first_seconds=time.monotonic()-started
        assert first['total']==100_005 and len(first['entries'])==12 and first['entries'][0]['file']['name']=='item-000000.geojson',first
        last=browse(folder=folder,after='f:store:'+folder+'/item-099999.geojson')
        assert last['total']==100_005 and len(last['entries'])==5 and last['next_cursor'] is None,last
        started=time.monotonic();search=browse(q='ITEM-100004.GEOJSON');search_seconds=time.monotonic()-started
        assert search['total']==1 and search['entries'][0]['file']['name']=='item-100004.geojson',search
        raw,_=call('/api/store/files?limit=1');legacy=json.loads(raw);assert legacy['total']==100_009 and len(legacy['files'])==1 and legacy['next_cursor'],legacy
        assert len(browse()['entries'])==3
        results['large_catalog']={'files':100_005,'first_page_rows':12,'last_page_rows':5,'global_search_matches':1,'first_page_seconds':first_seconds,'search_seconds':search_seconds,'legacy_response_bytes':len(raw)}
        if os.environ.get('RUSTMAP_BROWSE_BROWSER_DIST'):
            # Optional end-to-end browser proof using the actual Rust API,
            # not the mocked responsive Explorer contract test.
            from playwright.sync_api import sync_playwright
            with sync_playwright() as pw:
                browser=pw.chromium.launch(executable_path=os.environ.get('CHROME_PATH','/usr/bin/chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--disable-webgl','--disable-webgl2'])
                page=browser.new_page(viewport={'width':390,'height':844},color_scheme='dark')
                requests=[];errors=[];page.on('request',lambda r:requests.append(r.url));page.on('pageerror',lambda e:errors.append(str(e)))
                # Actual browser selects measured terrain in an empty third
                # project. The server persists both references atomically.
                call('/api/projects/c','POST',{'title':'Browser terrain','clone_configured':False})
                page.goto(base+'/studio?project=c&lang=ru&workspace=data');e=page.get_by_role('region',name='Хранилище файлов')
                e.get_by_role('button',name='raster',exact=False).click();e.get_by_role('button',name='dem.tif',exact=False).click()
                e.get_by_role('button',name='Использовать как рельеф').click();e.get_by_label('Тип модели высот').select_option('dtm');e.get_by_label('Высоты указаны в метрах').check()
                assert e.get_by_label('Добавить отмывку рельефа на 2D карту').is_checked()
                page.screenshot(path=str(out/'real-390-terrain-choice.png'))
                e.get_by_role('button',name='Назначить рельеф',exact=True).click();e.get_by_text('Рельеф 3D',exact=True).wait_for(timeout=30000)
                active=json.loads(call('/api/projects/c')[0])['active'];assert active['shared_dem']==dem and len(active['sources'])==1 and active['sources'][0]['elevation']==dem,active
                layer=active['nodes'][0];assert layer['source_id']==active['sources'][0]['id'] and layer['hillshade']['mode']=='multidirectional',layer
                png=call('/api/projects/c/tiles/'+layer['id']+'/15/16384/16384.png?renderer=cpu')[0];assert len(set(pixels(png).getdata()))>20
                page.screenshot(path=str(out/'real-390-terrain-attached.png'));(out/'browser-projected-hillshade.png').write_bytes(png)
                assert not list(projects.rglob('*.tif'))
                results['actual_browser_shared_dem']={'2d':layer['id'],'3d':active['shared_dem']['path'],'sha256':hashlib.sha256(png).hexdigest()}
                requests.clear()
                page.goto(base+'/studio?project=a&lang=ru&workspace=data');e=page.get_by_role('region',name='Хранилище файлов')
                e.get_by_role('button',name='data',exact=False).click();e.get_by_role('button',name=Path(directory).name,exact=False).click()
                e.get_by_role('button',name='item-000000.geojson',exact=False).wait_for(timeout=30000);assert e.locator('.store-row').count()==12
                page.screenshot(path=str(out/'browse-real-390-page1.png'))
                e.get_by_role('button',name='Следующая страница').click();e.get_by_role('button',name='item-000012.geojson',exact=False).wait_for(timeout=30000);assert e.locator('.store-row').count()==12
                e.get_by_role('textbox',name='Поиск файлов').fill('ITEM-100004.GEOJSON');e.get_by_role('button',name='item-100004.geojson',exact=False).wait_for(timeout=30000);assert e.locator('.store-row').count()==1
                page.screenshot(path=str(out/'browse-real-390-search.png'))
                assert not any('/api/store/files?' in r for r in requests),requests
                assert page.evaluate('document.documentElement.scrollWidth <= innerWidth+1') and not errors,errors
                results['large_catalog']['actual_browser_browse_requests']=sum('/api/store/browse?' in r for r in requests)
                browser.close()

finally:stop(p)
p=start(public=True)
try:
    call('/api/store/files',expected=403)
    call('/api/store/browse',expected=403)
finally:stop(p)
write(out/'metrics.json',results);print(json.dumps(results,indent=2))
