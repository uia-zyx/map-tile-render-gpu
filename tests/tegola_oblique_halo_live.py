#!/usr/bin/env python3
"""Real managed SQL + Tegola 3D halo regression on disposable PostGIS.
Run with the same arguments/environment as tegola_scheduled_original_live.py.
"""
import io,json,os,pathlib,re,tempfile,urllib.error,urllib.request
from urllib.parse import urlencode
from PIL import Image
from tegola_compiler_server_live import SERVER,GO,port,js,process
from tegola_original_rich_live import sql,counts

Z,X,Y=11,1280,740
ORIGIN=20037508.342789244
SCALE=2*ORIGIN/(2**Z)/256
def merc(px,py):return (-ORIGIN+(X*256+px)*SCALE,ORIGIN-(Y*256+py)*SCALE)
def get(url):
    try:
        with urllib.request.urlopen(url,timeout=90) as r:return r.status,r.headers,r.read()
    except urllib.error.HTTPError as e:return e.code,e.headers,e.read()

def run():
    generation=os.environ['MAP_POSTGIS_FINAL_STATIC_GENERATION']
    assert re.fullmatch('[0-9a-f]{16}',generation)
    schema='map_region_'+generation
    fixture='oblique-halo-oracle'
    cleanup=f"DELETE FROM {schema}.planet_osm_polygon WHERE id='{fixture}';"
    ll=merc(-100,220);ur=merc(210,30)
    sql(cleanup+f"INSERT INTO {schema}.planet_osm_polygon(id,name,kind,category,tags,label_priority,overview,way) VALUES ('{fixture}','Halo park','{fixture}','park','{{}}'::jsonb,80,'yes',ST_Multi(ST_MakeEnvelope({ll[0]},{ll[1]},{ur[0]},{ur[1]},3857)));")
    try:
      with tempfile.TemporaryDirectory() as td:
        root=pathlib.Path(td)
        for name in ('projects','export','cache','ipc','png'):(root/name).mkdir(mode=0o700)
        style={'fill':[.18,.68,.28,1],'stroke':[0,0,0,0],'width':0,'point':[0,0,0,0],'radius':0,'generalize':False}
        layer={'id':'overview-green','title':'Park overview','kind':'postgis','style':style,'min_zoom':11,'max_zoom':11,'postgis_simplify_m':60}
        conf=root/'config.json'
        conf.write_text(json.dumps({'renderer':'cpu','layers':[layer],'catalog':{'sources':[{'id':'regional','title':'Managed fixture','dsn_env':'MAP_REGION_DSN','tables':[{'id':'polygons','schema':schema,'table':'planet_osm_polygon','geometry_column':'way'}]}],'trees':[{'source_id':'regional','table_id':'polygons','nodes':[{'kind':'layer','layer_id':'overview-green','filter':{'op':'eq','column':'kind','value':fixture}}]}]}}))
        pointer=root/'managed-active';pointer.write_text(generation)
        p=port();base=f'http://127.0.0.1:{p}';prefix='/api/projects/oblique-halo-live'
        env=os.environ.copy();env.update(MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_CONFIG=str(conf),MAP_BIND=f'127.0.0.1:{p}',MAP_RENDERER='cpu',MAP_REQUIRE_HARDWARE_GPU='0',MAP_OBLIQUE_BACKEND='cpu',MAP_PROJECTS_DIR=str(root/'projects'),MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),MAP_TEGOLA_IPC_BINARY=str(GO),MAP_TEGOLA_ACTIVATION='1',MAP_MVT_ENABLE='1',MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_EPOCH='oblique-halo-test',MAP_DISK_TILE_CACHE_DIR=str(root/'png'),MAP_DISK_TILE_CACHE_MAX_MIB='64')
        with process(SERVER,[],env,root/'server.log','oblique-halo-live',health=base+'/healthz'):
            saved=js(base,'POST',prefix,{'title':'Oblique halo','clone_configured':True});rev=saved['revision']
            plan=js(base,'POST',prefix+'/tegola/prepare',{'revision':rev,'cache_maxzoom':14})
            assert plan['compile_ready'],plan
            mid=plan['map'];manifest=json.loads((root/'export'/'oblique-halo-live'/mid/'export.json').read_text())
            g=manifest['source_manifest']['layers'][0]
            assert g['source_zoom_policy'] and not g.get('original_geometry_type'),g
            act={'revision':rev,'cache_maxzoom':14,'probe':[Z,X,Y],'allow_quantized_preview':True,'offline_only':False}
            assert js(base,'POST',prefix+'/tegola/activate',act)['active']
            before=counts()
            # Geometry-only PNG remains encoded and does not touch direct SQL.
            status,_,raw=get(base+prefix+f'/composite/{Z}/{X}/{Y}.png?'+urlencode({'layers':'overview-green','renderer':'cpu'}))
            assert status==200 and Image.open(io.BytesIO(raw)).convert('RGBA').getchannel('A').getbbox()
            assert counts()[1]==before[1]
            path=base+prefix+f'/tiles3d/{Z}/{X}/{Y}.png?layers=overview-green&tilt=0&lighting=day&dem=off'
            last=None
            for i in range(2):
                start=counts()
                status,h,raw=get(path)
                assert status==200 and h['X-Map-3D-Source-Fallback']=='managed-sql-halo' and h['X-Map-3D-Source-Fallback-Layers']=='1',(status,raw[:200])
                assert h['X-Map-3D-Cache']=='rendered' and raw[:8]==b'\x89PNG\r\n\x1a\n'
                if last is not None:assert raw==last,'unstable fallback PNG'
                last=raw
                assert counts()[1]==start[1]+1,(start,counts())
            # Same immutable generation is now offline. Its ready ordinary
            # Tegola key exists, but 3D's larger halo is not encoded.
            act['offline_only']=True
            assert js(base,'POST',prefix+'/tegola/activate',act)['offline_only']
            start=counts();status,h,raw=get(path)
            assert status==422 and b'tegola_coverage' in raw,(status,raw[:500])
            assert counts()[1]==start[1],(start,counts())
        print('TEGOLA_OBLIQUE_HALO_PASS exact online SQL halo only; no stale/offline bypass; no cache replay',flush=True)
    finally:sql(cleanup)

if __name__=='__main__':run()
