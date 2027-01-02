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
    assert not list(projects.rglob('*.tif')) and not list(projects.rglob('*.geojson'))
finally:stop(p)
p=start(public=True)
try:call('/api/store/files',expected=403)
finally:stop(p)
write(out/'metrics.json',results);print(json.dumps(results,indent=2))
