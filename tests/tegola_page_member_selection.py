#!/usr/bin/env python3
"""Actual complete-feature pages: membership-aware viewport selection excludes
narrow rows outside their own paint extent, not the broad member's label extent.
The oracle is independent PostGIS GeoJSON (unclipped).
"""
import io,json,math,os,pathlib,re,tempfile
from urllib.parse import urlencode
from PIL import Image
from tegola_compiler_server_live import SERVER,GO,OUT,port,js,process,call
from tegola_original_rich_live import sql,counts
Z,X,Y=19,160000,160016
ORIGIN=20037508.342789244
def page_queries():
 return int(sql("SELECT coalesce(sum(calls),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query ILIKE '%__rms_bucket%' AND query ILIKE '%ST_AsMVT%' AND query NOT ILIKE '%pg_stat_statements%';"))
def rgba(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
def run():
 generation=os.environ['MAP_POSTGIS_FINAL_STATIC_GENERATION'];assert re.fullmatch('[a-f0-9]{16}',generation)
 schema='map_region_'+generation
 cleanup=f"DELETE FROM {schema}.planet_osm_line WHERE id LIKE 'page-member-fixture-%';"
 # Dense narrow-member rows all intersect the broad member's label halo,
 # but are outside the narrow member's stroke buffer. Narrow and broad
 # both use complete original geometry, one parent and distinct tokens.
 sql(cleanup+f"""WITH b AS (SELECT ST_Centroid(ST_TileEnvelope({Z},{X},{Y})) c), p AS (
 SELECT id,ST_Translate(c,-30.+id/340.+1.*i/19.,CASE WHEN id%2=0 THEN -210. ELSE 210. END+1.2 * sin(id*17+i*.57)) pt,i
 FROM b,generate_series(0,20423) id,generate_series(0,19) i)
 INSERT INTO {schema}.planet_osm_line(id,name,kind,category,tags,label_priority,overview,way)
 SELECT 'page-member-fixture-noise-'||id,'Distant '||id,'page-member-oracle','narrow','{{}}'::jsonb,id%9,'no',ST_Multi(ST_MakeLine(pt ORDER BY i)) FROM p GROUP BY id;
 WITH b AS (SELECT ST_Centroid(ST_TileEnvelope({Z},{X},{Y})) c), p AS (
 SELECT id,i,ST_Translate(c,-180.+i*6.,-103.+((id-1)%2)*58.+0.7*i+2.*sin(i*.18)) pt FROM b,generate_series(1,4) id,generate_series(0,60) i)
 INSERT INTO {schema}.planet_osm_line(id,name,kind,category,tags,label_priority,overview,way)
 SELECT 'page-member-fixture-cross-'||id,'Crossing '||id,'page-member-oracle',CASE WHEN id<=2 THEN 'broad' ELSE 'narrow' END,'{{}}'::jsonb,80,'no',ST_Multi(ST_MakeLine(pt ORDER BY i)) FROM p GROUP BY id;
 ANALYZE {schema}.planet_osm_line;""")
 try:
  with tempfile.TemporaryDirectory() as td:
   root=pathlib.Path(td)
   for name in ('projects','export','cache','ipc'):(root/name).mkdir(mode=0o700)
   conf=root/'config.json'
   style={'fill':[0,0,0,0],'stroke':[.12,.25,.8,1],'width':2.8,'point':[0,0,0,0],'radius':0,'generalize':True,'generalization':{'max_zoom':22,'line_tolerance_px':0.5,'min_polygon_bbox_px2':0,'min_line_extent_px':1.0,'point_cell_px':0,'polygon_tolerance_px':0,'aggregate_buildings':False},'label':{'field':'name','size':16,'color':[.1,.1,.15,1],'halo':[1,1,1,1],'halo_width':1.5,'placement':'line','line_layout':'follow_curve','max_turn_deg':45,'repeat_distance':180,'min_zoom':19,'max_zoom':22,'priority_field':'label_priority','font_family':'liberation_sans'}}
   narrow={k:v for k,v in style.items() if k!='label'};narrow['stroke']=[.7,.1,.15,1]
   conf.write_text(json.dumps({'renderer':'cpu','layers':[],'catalog':{'sources':[{'id':'regional','title':'Managed fixture','dsn_env':'MAP_REGION_DSN','tables':[{'id':'lines','schema':schema,'table':'planet_osm_line','geometry_column':'way'}]}]}}))
   # Each logical member has an independent input filter and source
   # envelope. Whole original features are selected by PostGIS, no MVT
   # decoding, and the dense narrow noise must be eligible by the broad
   # envelope but not by the narrow one.
   frame=lambda pad:f"ST_Expand(ST_Envelope(ST_Collect(ST_TileEnvelope({Z},{X},{Y}),ST_TileEnvelope({Z},{X},{Y+1}))),{pad}.*(ST_XMax(ST_TileEnvelope({Z},{X},{Y}))-ST_XMin(ST_TileEnvelope({Z},{X},{Y})))/256.)"
   broad_frame=frame(1200);narrow_frame=frame(64)
   broad_noise,narrow_noise=map(int,sql(f"SELECT count(*) FILTER(WHERE ST_Intersects(way,{broad_frame})),count(*) FILTER(WHERE ST_Intersects(way,{narrow_frame})) FROM {schema}.planet_osm_line WHERE id LIKE 'page-member-fixture-noise-%';").split('|'))
   assert broad_noise==20424 and narrow_noise==0,(broad_noise,narrow_noise)
   oracle=[]
   for cat,paint,extent in [('broad',style,broad_frame),('narrow',narrow,narrow_frame)]:
    data=sql(f"""SELECT json_build_object('type','FeatureCollection','features',json_agg(json_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(way,4326),15)::json,'properties',json_build_object('name',name,'label_priority',label_priority)) ORDER BY ST_XMin(Box3D(way)),ST_YMin(Box3D(way)),id)) FROM {schema}.planet_osm_line WHERE kind='page-member-oracle' AND category='{cat}' AND ST_Intersects(way,{extent});""")
    features=json.loads(data)['features'];assert features and len(features)<=2,features
    source=root/f'{cat}.geojson';source.write_text(data)
    oracle.append({'id':cat,'title':cat,'kind':'geojson','path':str(source),'style':paint,'min_zoom':19,'max_zoom':22})
   original=root/'original.json';original.write_text(json.dumps({'renderer':'cpu','layers':oracle}))
   p=port();base=f'http://127.0.0.1:{p}';prefix='/api/projects/page-member-live';q=port();other=f'http://127.0.0.1:{q}'
   pointer=root/'managed-active';pointer.write_text(generation)
   env=os.environ.copy();env.update(MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_CONFIG=str(conf),MAP_BIND=f'127.0.0.1:{p}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),MAP_TEGOLA_IPC_BINARY=str(GO),MAP_TEGOLA_ACTIVATION='1',MAP_MVT_ENABLE='1',MAP_DISK_TILE_CACHE_MODE='off')
   oe={k:v for k,v in os.environ.items() if not k.startswith('MAP_')};oe.update(MAP_CONFIG=str(original),MAP_BIND=f'127.0.0.1:{q}',MAP_RENDERER='cpu',MAP_DISK_TILE_CACHE_MODE='off')
   def get(host,pp,y):
    st,raw=call(host,'GET',pp+f'/composite/{Z}/{X}/{y}.png?'+urlencode({'layers':'broad,narrow','renderer':'cpu','priorities':'0,1'}));assert st==200,(st,raw[:500]);return rgba(raw)
   def compare(y):
    a,b=get(base,prefix,y),get(other,'',y)
    assert a.getchannel('A').getbbox() and a.tobytes()==b.tobytes(),(y,sum(v!=w for v,w in zip(a.tobytes(),b.tobytes())))
    return a
   with process(SERVER,[],oe,root/'oracle.log','page-member-oracle',health=other+'/healthz'):
    with process(SERVER,[],env,root/'select.log','page-member',health=base+'/healthz'):
     js(base,'POST',prefix,{'title':'Paged member viewport selection','clone_configured':False})
     draft={'title':'Paged member viewport selection','sources':[{'kind':'catalog','id':'lines','source_id':'regional','table_id':'lines'}],'nodes':[{'kind':'layer','id':cat,'title':cat,'source_id':'lines','filter':{'op':'and','children':[{'op':'eq','column':'kind','value':'page-member-oracle'},{'op':'eq','column':'category','value':cat}]},'style':paint,'min_zoom':19,'max_zoom':22} for cat,paint in [('broad',style),('narrow',narrow)]]}
     rev=js(base,'PUT',prefix,draft)['revision']
     plan=js(base,'POST',prefix+'/tegola/prepare',{'revision':rev,'cache_maxzoom':14});assert plan['compile_ready'] and plan['query_groups']==1,plan
     manifest=json.loads((root/'export'/'page-member-live'/plan['map']/'export.json').read_text());g=manifest['source_manifest']['layers'][0]
     assert len(g['members'])==2 and g['native_original_page_profile']=='rms-pages-v1',g
     before=counts();page_before=page_queries();act=js(base,'POST',prefix+'/tegola/activate',{'revision':rev,'cache_maxzoom':14,'probe':[Z,X,Y],'allow_quantized_preview':True})
     assert act['active'] and counts()==(before[0]+2,before[1]) and page_queries()==page_before+1,(act,before,counts(),page_before,page_queries())
     receipts=list((root/'cache'/plan['map']).rglob('*.rms-pages.json'));assert len(receipts)==1,receipts
     receipt=json.loads(receipts[0].read_text());pages=receipt['pages'];budgets=receipt['budgets']
     assert sum(d['features'] for d in pages)==20428 and len(pages)>1,receipt
     assert (receipt['z'],receipt['x'],receipt['y'])==(14,5000,5000),receipt
     # Verify the test actually defeats old coarse page-level admission.
     span=2*ORIGIN/(2**Z);xmin=-ORIGIN+X*span-1200*span/256;xmax=-ORIGIN+(X+1)*span+1200*span/256
     ymax=ORIGIN-Y*span+1200*span/256;ymin=ORIGIN-(Y+1)*span-1200*span/256
     ll=lambda x,y:(x/ORIGIN*180,math.degrees(math.atan(math.sinh(y/ORIGIN*math.pi))))
     bx=(*ll(xmin,ymin),*ll(xmax,ymax))
     hits=[(d,b) for d,b in zip(pages,budgets) if d['bbox'][0]<=bx[2] and d['bbox'][2]>=bx[0] and d['bbox'][1]<=bx[3] and d['bbox'][3]>=bx[1]]
     assert sum(d['features'] for d,b in hits)>20000 or sum(b['decoded_bytes'] for d,b in hits)>32*1024*1024,(len(hits),receipt)
     # Both layers and adjacent child tiles are capped at the same z14
     # source key. One failed ordinary size probe + one complete page query.
     left=compare(Y);assert counts()==(before[0]+2,before[1]),('first child',before,counts())
     right=compare(Y+1);assert counts()==(before[0]+2,before[1]),('same-anchor adjacent south child',before,counts())
    with process(SERVER,[],env,root/'warm.log','page-member-warm',health=base+'/healthz'):
     assert compare(Y).tobytes()==left.tobytes() and compare(Y+1).tobytes()==right.tobytes()
     assert counts()==(before[0]+2,before[1]) and page_queries()==page_before+1,('restart',before,counts(),page_before,page_queries())
   OUT.mkdir(parents=True,exist_ok=True);left.save(OUT/'page-member-left.png');right.save(OUT/'page-member-right.png')
   print('TEGOLA_PAGE_MEMBER_SELECTION_PASS complete20428, actual page false positives',sum(d['features'] for d,b in hits),'two independent members exact adjacent RGBA, warm/restart SQL0',flush=True)
 finally:sql(cleanup)
if __name__=='__main__':run()
