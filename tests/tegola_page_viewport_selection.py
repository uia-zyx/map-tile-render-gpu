#!/usr/bin/env python3
"""Actual complete-feature pages: page bbox false positives must not exhaust the
selected native scene. The oracle is independent PostGIS GeoJSON (unclipped).
"""
import io,json,math,os,pathlib,re,tempfile
from urllib.parse import urlencode
from PIL import Image
from tegola_compiler_server_live import SERVER,GO,OUT,port,js,process,call
from tegola_original_rich_live import sql,counts
Z,X,Y=16,39616,20983
ORIGIN=20037508.342789244
def rgba(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
def run():
 generation=os.environ['MAP_POSTGIS_FINAL_STATIC_GENERATION'];assert re.fullmatch('[a-f0-9]{16}',generation)
 schema='map_region_'+generation
 cleanup=f"DELETE FROM {schema}.planet_osm_line WHERE id LIKE 'page-select-fixture-%';"
 # All noise rows alternate between two distant horizontal bands. Sorting by
 # x means each physical page's conservative bounding box spans the viewport;
 # the individual complete geometries do not. Long crossing roads remain in
 # both adjacent child views, including their curves and full label phase.
 sql(cleanup+f"""WITH b AS (SELECT ST_Centroid(ST_TileEnvelope({Z},{X},{Y})) c), p AS (
 SELECT id,ST_Translate(c,-400.+id/30.+10.*i/19.,CASE WHEN id%2=0 THEN -8000. ELSE 8000. END+12.*sin(id*17+i*.57)) pt,i
 FROM b,generate_series(0,20423) id,generate_series(0,19) i)
 INSERT INTO {schema}.planet_osm_line(id,name,kind,category,tags,label_priority,overview,way)
 SELECT 'page-select-fixture-noise-'||id,'Distant '||id,'page-select-oracle','road','{{}}'::jsonb,id%9,'no',ST_Multi(ST_MakeLine(pt ORDER BY i)) FROM p GROUP BY id;
 WITH b AS (SELECT ST_Centroid(ST_TileEnvelope({Z},{X},{Y})) c), p AS (
 SELECT id,i,ST_Translate(c,-3900.+i*130.,-1150.+id*500.+10.*i+70.*sin(i*.18)) pt FROM b,generate_series(1,2) id,generate_series(0,60) i)
 INSERT INTO {schema}.planet_osm_line(id,name,kind,category,tags,label_priority,overview,way)
 SELECT 'page-select-fixture-cross-'||id,'Crossing '||id,'page-select-oracle','road','{{}}'::jsonb,80,'no',ST_Multi(ST_MakeLine(pt ORDER BY i)) FROM p GROUP BY id;
 ANALYZE {schema}.planet_osm_line;""")
 try:
  with tempfile.TemporaryDirectory() as td:
   root=pathlib.Path(td)
   for name in ('projects','export','cache','ipc'):(root/name).mkdir(mode=0o700)
   conf=root/'config.json'
   style={'fill':[0,0,0,0],'stroke':[.12,.25,.8,1],'width':2.8,'point':[0,0,0,0],'radius':0,'generalize':False,'label':{'field':'name','size':16,'color':[.1,.1,.15,1],'halo':[1,1,1,1],'halo_width':1.5,'placement':'line','line_layout':'follow_curve','max_turn_deg':45,'repeat_distance':180,'min_zoom':16,'max_zoom':22,'priority_field':'label_priority','font_family':'liberation_sans'}}
   conf.write_text(json.dumps({'renderer':'cpu','layers':[],'catalog':{'sources':[{'id':'regional','title':'Managed fixture','dsn_env':'MAP_REGION_DSN','tables':[{'id':'lines','schema':schema,'table':'planet_osm_line','geometry_column':'way'}]}]}}))
   # The two adjacent child frames use the real 1200px label halo. Independent
   # spatial SQL selects complete source geometries, not encoded packets.
   data=sql(f"""WITH t AS(SELECT ST_Collect(ST_TileEnvelope({Z},{X},{Y}),ST_TileEnvelope({Z},{X},{Y+1})) g), frame AS(SELECT ST_Expand(ST_Envelope(g),1200.*(ST_XMax(ST_TileEnvelope({Z},{X},{Y}))-ST_XMin(ST_TileEnvelope({Z},{X},{Y})))/256.) g FROM t)
   SELECT json_build_object('type','FeatureCollection','features',json_agg(json_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(way,4326),15)::json,'properties',json_build_object('name',name,'label_priority',label_priority)) ORDER BY ST_XMin(Box3D(way)),ST_YMin(Box3D(way)),id)) FROM {schema}.planet_osm_line,frame WHERE kind='page-select-oracle' AND ST_Intersects(way,frame.g);""")
   oracle=json.loads(data);assert len(oracle['features'])==2,oracle
   source=root/'original.geojson';source.write_text(data)
   original=root/'original.json';original.write_text(json.dumps({'renderer':'cpu','layers':[{'id':'road','title':'Road','kind':'geojson','path':str(source),'style':style,'min_zoom':16,'max_zoom':22}]}))
   p=port();base=f'http://127.0.0.1:{p}';prefix='/api/projects/page-select-live';q=port();other=f'http://127.0.0.1:{q}'
   pointer=root/'managed-active';pointer.write_text(generation)
   env=os.environ.copy();env.update(MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_CONFIG=str(conf),MAP_BIND=f'127.0.0.1:{p}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),MAP_TEGOLA_IPC_BINARY=str(GO),MAP_TEGOLA_ACTIVATION='1',MAP_MVT_ENABLE='1',MAP_DISK_TILE_CACHE_MODE='off')
   oe={k:v for k,v in os.environ.items() if not k.startswith('MAP_')};oe.update(MAP_CONFIG=str(original),MAP_BIND=f'127.0.0.1:{q}',MAP_RENDERER='cpu',MAP_DISK_TILE_CACHE_MODE='off')
   def get(host,pp,y):
    st,raw=call(host,'GET',pp+f'/composite/{Z}/{X}/{y}.png?'+urlencode({'layers':'road','renderer':'cpu','priorities':'0'}));assert st==200,(st,raw[:500]);return rgba(raw)
   def compare(y):
    a,b=get(base,prefix,y),get(other,'',y)
    assert a.getchannel('A').getbbox() and a.tobytes()==b.tobytes(),(y,sum(v!=w for v,w in zip(a.tobytes(),b.tobytes())))
    return a
   with process(SERVER,[],oe,root/'oracle.log','page-select-oracle',health=other+'/healthz'):
    with process(SERVER,[],env,root/'select.log','page-select',health=base+'/healthz'):
     js(base,'POST',prefix,{'title':'Paged viewport selection','clone_configured':False})
     draft={'title':'Paged viewport selection','sources':[{'kind':'catalog','id':'lines','source_id':'regional','table_id':'lines'}],'nodes':[{'kind':'layer','id':'road','title':'Road','source_id':'lines','filter':{'op':'eq','column':'kind','value':'page-select-oracle'},'style':style,'min_zoom':16,'max_zoom':22}]}
     rev=js(base,'PUT',prefix,draft)['revision']
     plan=js(base,'POST',prefix+'/tegola/prepare',{'revision':rev,'cache_maxzoom':22});assert plan['compile_ready'],plan
     before=counts();act=js(base,'POST',prefix+'/tegola/activate',{'revision':rev,'cache_maxzoom':22,'probe':[Z,X,Y],'allow_quantized_preview':True})
     assert act['active'] and counts()==(before[0]+1,before[1]),(act,before,counts())
     receipts=list((root/'cache'/plan['map']).rglob('*.rms-pages.json'));assert len(receipts)==1,receipts
     receipt=json.loads(receipts[0].read_text());pages=receipt['pages'];budgets=receipt['budgets']
     assert sum(d['features'] for d in pages)==20426 and len(pages)>1,receipt
     assert (receipt['z'],receipt['x'],receipt['y'])==(11,1238,655),receipt
     # Verify the test actually defeats old coarse page-level admission.
     span=2*ORIGIN/(2**Z);xmin=-ORIGIN+X*span-1200*span/256;xmax=-ORIGIN+(X+1)*span+1200*span/256
     ymax=ORIGIN-Y*span+1200*span/256;ymin=ORIGIN-(Y+1)*span-1200*span/256
     ll=lambda x,y:(x/ORIGIN*180,math.degrees(math.atan(math.sinh(y/ORIGIN*math.pi))))
     bx=(*ll(xmin,ymin),*ll(xmax,ymax))
     hits=[(d,b) for d,b in zip(pages,budgets) if d['bbox'][0]<=bx[2] and d['bbox'][2]>=bx[0] and d['bbox'][1]<=bx[3] and d['bbox'][3]>=bx[1]]
     assert sum(d['features'] for d,b in hits)>20000 or sum(b['decoded_bytes'] for d,b in hits)>32*1024*1024,(len(hits),receipt)
     # Keep X fixed: east neighbor X+1 can legitimately select a finer
     # z12 source; these north/south neighbors need the identical z11 key.
     left=compare(Y);assert counts()==(before[0]+1,before[1]),('first child',before,counts())
     right=compare(Y+1);assert counts()==(before[0]+1,before[1]),('same-anchor adjacent south child',before,counts())
    with process(SERVER,[],env,root/'warm.log','page-select-warm',health=base+'/healthz'):
     assert compare(Y).tobytes()==left.tobytes() and compare(Y+1).tobytes()==right.tobytes()
     assert counts()==(before[0]+1,before[1]),('restart',before,counts())
   OUT.mkdir(parents=True,exist_ok=True);left.save(OUT/'page-selected-left.png');right.save(OUT/'page-selected-right.png')
   print('TEGOLA_PAGE_VIEWPORT_SELECTION_PASS complete20426, actual page false positives',sum(d['features'] for d,b in hits),'selected2 long crossing roads exact adjacent RGBA, warm/restart SQL0',flush=True)
 finally:sql(cleanup)
if __name__=='__main__':run()
