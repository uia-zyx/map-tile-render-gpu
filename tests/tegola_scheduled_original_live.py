#!/usr/bin/env python3
"""Actual scheduled complete source geometry with exact-XYZ large label halo.
Independent oracle reads PostGIS ST_SimplifyPreserveTopology directly.
No clipped MVT imitation, coarser ancestor or source fallback.
"""
import io,json,os,pathlib,re,tempfile
from urllib.parse import urlencode
from PIL import Image
from tegola_compiler_server_live import SERVER,GO,OUT,port,call,js,process
from tegola_original_rich_live import sql,counts,q
Z=14;X=5000;Y=5000;ORIGIN=20037508.342789244;SCALE=2*ORIGIN/(2**Z)/256
def merc(px,py):return (-ORIGIN+(X*256+px)*SCALE,ORIGIN-(Y*256+py)*SCALE)
def run():
    generation=os.environ['MAP_POSTGIS_FINAL_STATIC_GENERATION'];assert re.fullmatch('[0-9a-f]{16}',generation)
    schema='map_region_'+generation
    points=[(-60,100),(70,100),(100,102),(180,100),(240,110),(300,112),(400,106),(560,100)]
    line='LINESTRING('+','.join(f'{x:.12f} {y:.12f}' for x,y in map(lambda p:merc(*p),points))+')'
    cleanup=f"DELETE FROM {schema}.planet_osm_line WHERE id='scheduled-original-oracle';"
    sql(cleanup+f"INSERT INTO {schema}.planet_osm_line(id,name,kind,category,tags,label_priority,overview,way) VALUES ('scheduled-original-oracle','Curving river','scheduled-oracle','river','{{}}'::jsonb,80,'yes',ST_Multi(ST_GeomFromText({q(line)},3857)));")
    try:
      with tempfile.TemporaryDirectory() as td:
        root=pathlib.Path(td)
        for name in ('projects','export','cache','ipc'):(root/name).mkdir(mode=0o700)
        style={'fill':[0,0,0,0],'stroke':[.12,.25,.8,1],'width':2.8,'point':[0,0,0,0],'radius':0,'generalize':True,
               'generalization':{'max_zoom':14,'line_tolerance_px':0.55,'min_polygon_bbox_px2':0,'min_line_extent_px':1.0,'point_cell_px':0,'polygon_tolerance_px':0,'aggregate_buildings':False},
               'label':{'field':'name','size':16,'color':[.1,.1,.15,1],'halo':[1,1,1,1],'halo_width':1.5,'placement':'line','line_layout':'follow_curve','max_turn_deg':45,'repeat_distance':180,'min_zoom':14,'max_zoom':14,'priority_field':'label_priority','font_family':'liberation_sans'}}
        layer={'id':'overview-stream','title':'Scheduled stream','kind':'postgis','style':style,'min_zoom':14,'max_zoom':14,'postgis_simplify_m':60}
        conf=root/'config.json'
        conf.write_text(json.dumps({'renderer':'cpu','layers':[layer],'catalog':{'sources':[{'id':'regional','title':'Managed fixture','dsn_env':'MAP_REGION_DSN','tables':[{'id':'lines','schema':schema,'table':'planet_osm_line','geometry_column':'way'}]}],'trees':[{'source_id':'regional','table_id':'lines','nodes':[{'kind':'layer','layer_id':'overview-stream','filter':{'op':'eq','column':'kind','value':'scheduled-oracle'}}]}]}}))
        # Line source policy keeps configured 60m simplification at actual z14.
        raw=sql(f"""SELECT json_build_object('type','FeatureCollection','features',json_agg(json_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(ST_SimplifyPreserveTopology(way,60),4326),15)::json,'properties',json_build_object('name',name,'label_priority',label_priority)))) FROM {schema}.planet_osm_line WHERE id='scheduled-original-oracle';""")
        (root/'reference.geojson').write_text(raw);ref=root/'reference.json';rl={**layer,'kind':'geojson','path':str(root/'reference.geojson')};rl.pop('postgis_simplify_m')
        ref.write_text(json.dumps({'renderer':'cpu','layers':[rl]}))
        p,qport=port(),port();base=f'http://127.0.0.1:{p}';other=f'http://127.0.0.1:{qport}';prefix='/api/projects/scheduled-original-live'
        pointer=root/'managed-active';pointer.write_text(generation)
        env=os.environ.copy();env.update(MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_CONFIG=str(conf),MAP_BIND=f'127.0.0.1:{p}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),MAP_TEGOLA_IPC_BINARY=str(GO),MAP_TEGOLA_ACTIVATION='1',MAP_MVT_ENABLE='1',MAP_DISK_TILE_CACHE_MODE='off')
        oracle={k:v for k,v in os.environ.items() if not k.startswith('MAP_')};oracle.update(MAP_CONFIG=str(ref),MAP_BIND=f'127.0.0.1:{qport}',MAP_RENDERER='cpu',MAP_DISK_TILE_CACHE_MODE='off')
        def render(host,pre,x):
            status,raw=call(host,'GET',pre+f'/composite/{Z}/{x}/{Y}.png?'+urlencode({'layers':'overview-stream','renderer':'cpu','priorities':'0'}));assert status==200,(status,raw[:500])
            return Image.open(io.BytesIO(raw)).convert('RGBA')
        def compare(x):
            a,b=render(base,prefix,x),render(other,'',x)
            assert a.getchannel('A').getbbox() and a.tobytes()==b.tobytes(),(x,sum(v!=w for v,w in zip(a.tobytes(),b.tobytes())))
            return a
        with process(SERVER,[],oracle,root/'oracle.log','scheduled-reference',health=other+'/healthz'):
          with process(SERVER,[],env,root/'cold.log','scheduled-cold',health=base+'/healthz'):
            saved=js(base,'POST',prefix,{'title':'Scheduled original','clone_configured':True});rev=saved['revision']
            plan=js(base,'POST',prefix+'/tegola/prepare',{'revision':rev,'cache_maxzoom':14});assert plan['compile_ready'] and not plan['maplibre_style_compatible'],plan
            mid=plan['map'];manifest=json.loads((root/'export'/'scheduled-original-live'/mid/'export.json').read_text());g=manifest['source_manifest']['layers'][0]
            assert g['source_zoom_policy'] and g['original_geometry_type']=='MultiLineString' and 'ST_SimplifyPreserveTopology' in g['sql'] and '!PIXEL_WIDTH!*1200' in g['sql'],g
            before=counts();act=js(base,'POST',prefix+'/tegola/activate',{'revision':rev,'cache_maxzoom':14,'probe':[Z,X,Y],'allow_quantized_preview':True})
            assert act['active'] and counts()==(before[0]+1,before[1])
            left=compare(X);right=compare(X+1);assert counts()==(before[0]+2,before[1])
            for x in (X,X+1):
                path=root/'cache'/mid/g['name']/str(Z)/str(x)/str(Y)
                assert path.is_file() and path.with_name(path.name+'.rms-proof.json').is_file(),path
            assert not (root/'cache'/mid/g['name']/'13').exists(),'scheduled source attempted ancestor substitution'
            status,_=call(base,'GET',prefix+f'/tegola/tiles/{Z}/{X}/{Y}.pbf?'+urlencode({'map':mid,'rev':rev}));assert status==400
            OUT.mkdir(parents=True,exist_ok=True);left.save(OUT/'scheduled-original-left.png');right.save(OUT/'scheduled-original-right.png')
          with process(SERVER,[],env,root/'warm.log','scheduled-warm',health=base+'/healthz'):
            assert compare(X).tobytes()==left.tobytes() and compare(X+1).tobytes()==right.tobytes() and counts()==(before[0]+2,before[1])
        print('TEGOLA_SCHEDULED_ORIGINAL_PASS exact actual XYZ source simplification and shared curved labels, adjacent RGBA parity, two keys and zero restart SQL',flush=True)
    finally:sql(cleanup)
if __name__=='__main__':run()
