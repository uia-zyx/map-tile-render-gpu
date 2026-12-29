#!/usr/bin/env python3
"""Local/hosted native expanded-render oracle on disposable PostgreSQL.

Uses the actual saved compiler manifest, real PostGIS MVT, exact file digest
and production offline activation API. Fixture writes standard ready bytes
and proofs explicitly; it does NOT claim to test the Go publication protocol
(the separate managed live HTTP test covers the actual producer cold path).
No user database/files, no alternate rendering or direct SQL fallback.
"""
import gzip,hashlib,io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();container=sys.argv[2];database=sys.argv[3] if len(sys.argv)>3 else 'map_test'
admin=os.environ.get('TEGOLA_TEST_ADMIN','postgres');schema='tegola_metatile_oracle';project='expansion-oracle';prefix='/api/projects/'+project
z=14;x=y=5000;o=20037508.342789244

def sql(q):
 return subprocess.check_output((['docker','exec',container] if container!='local' else [])+['psql','-XqAt','-v','ON_ERROR_STOP=1','-U',admin,'-d',database,'-c',q],text=True).strip()
def count():
 q="""SELECT coalesce(sum(calls) FILTER (WHERE query ILIKE '%ST_AsMVT%'),0),coalesce(sum(calls) FILTER (WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED'),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader')"""
 return sql(q)
# Real geometries lie exactly on the encoded source grid, crossing the
# requested internal cell seam. No accidental quantization tolerance.
width=2*o/2**z;left=-o+x*width;top=o-y*width;grid=width/4096
p=lambda gx,gy:(left+gx*grid,top-gy*grid)
ll=p(2112,2480);ur=p(2496,2112);center=p(2304,2304);patch_ll=p(2108,2110);patch_ur=p(2118,2106)
sql(f"CREATE SCHEMA {schema}; CREATE TABLE {schema}.parks (name text NOT NULL,geom geometry(Polygon,3857)); CREATE TABLE {schema}.points(name text NOT NULL,geom geometry(Point,3857)); INSERT INTO {schema}.parks VALUES ('Park',ST_MakeEnvelope({ll[0]},{ll[1]},{ur[0]},{ur[1]},3857)); INSERT INTO {schema}.parks VALUES ('Edge patch',ST_MakeEnvelope({patch_ll[0]},{patch_ll[1]},{patch_ur[0]},{patch_ur[1]},3857)); INSERT INTO {schema}.points VALUES ('Seam',ST_SetSRID(ST_MakePoint({center[0]},{center[1]}),3857)); CREATE INDEX ON {schema}.parks USING gist(geom);CREATE INDEX ON {schema}.points USING gist(geom);GRANT USAGE ON SCHEMA {schema} TO map_reader;GRANT SELECT ON ALL TABLES IN SCHEMA {schema} TO map_reader")
try:
 with tempfile.TemporaryDirectory() as td:
  root=pathlib.Path(td)
  for name in ('projects','export','cache','ipc','png'):(root/name).mkdir(mode=0o700)
  styles={'park':{'generalize':False,'fill':[0.7,0.2,0.5,1],'stroke':[0,0,0,0],'width':0,'point':[0,0,0,0],'radius':0},'point':{'generalize':False,'fill':[0,0,0,0],'stroke':[0,0,0,0],'width':0,'point':[1,1,0,1],'radius':5,'label':{'field':'name','size':20,'min_zoom':18,'max_zoom':22,'placement':'point','color':[0.05,0.08,0.1,1],'halo':[1,1,1,1],'halo_width':2}}}
  layers=[];tables=[]
  for id,table in [('park','parks'),('point','points')]:
   # Independent exact original native geometry from the disposable source;
   # direct static GeoJSON server uses no project cache/native decoder.
   g=json.loads(sql(f"SELECT json_build_object('type','FeatureCollection','features',json_agg(json_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform(geom,4326),15,0)::json,'properties',json_build_object('name',name)))) FROM {schema}.{table}"))
   f=root/(table+'.geojson');f.write_text(json.dumps(g));layers.append({'id':id,'title':id,'kind':'geojson','path':str(f),'style':styles[id]});tables.append({'id':table,'schema':schema,'table':table,'geometry_column':'geom'})
  cfg={'renderer':'cpu','layers':layers,'catalog':{'sources':[{'id':'fixture','title':'Disposable PostGIS','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':tables}]}}
  (root/'config.json').write_text(json.dumps(cfg))
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
  env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_EPOCH='tegola-metatile-offline-fixture-v1',MAP_DISK_TILE_CACHE_DIR=str(root/'png'),MAP_DISK_TILE_CACHE_MAX_MIB='256',MAP_DISK_TILE_CACHE_RESERVE_MIB='0',MAP_DISK_TILE_CACHE_TTL_SECS='3600',MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),MAP_TEGOLA_ACTIVATION='1',MAP_TEGOLA_EXTERNAL_REVISIONS_JSON='{"fixture":"fixture-v1"}',MAP_TEGOLA_PROJECT_FIELDS_JSON=json.dumps({f'project/{project}/point':['name']}),MAP_MVT_ENABLE='1',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
  def call(path,body=None,method=None):
   rq=urllib.request.Request(base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'})
   try:r=urllib.request.urlopen(rq,timeout=120)
   except urllib.error.HTTPError as e:r=e
   with r:return r.status,r.headers,r.read()
  def js(path,body=None,method=None):
   code,h,raw=call(path,body,method);assert code==200,(path,code,raw[:2000]);return json.loads(raw)
  def image(path,size):
   code,h,raw=call(path);assert code==200,(path,code,raw[:1000]);im=Image.open(io.BytesIO(raw)).convert('RGBA');assert im.size==(size,size);return im,raw,h
  def meta(scope,zz=18,xx=80008,yy=80008,span=2,**extra):return scope+f'/metatiles/{zz}/{xx}/{yy}.png?'+urllib.parse.urlencode({'layers':'park,point','renderer':'cpu','priorities':'0,1','buffer':4,'span':span,**extra})
  def wms(scope,xx,yy):
   z=18;d=2*o/(2**z);bbox=(-o+xx*d,o-(yy+1)*d,-o+(xx+1)*d,o-yy*d)
   return scope+'/wms?'+urllib.parse.urlencode({'SERVICE':'WMS','VERSION':'1.1.1','REQUEST':'GetMap','SRS':'EPSG:3857','BBOX':','.join(map(str,bbox)),'WIDTH':256,'HEIGHT':256,'LAYERS':'park,point','STYLES':'','FORMAT':'image/png','TRANSPARENT':'TRUE','DECLUTTER':'shared','BUFFER':4,'PRIORITIES':'0,1','renderer':'cpu'})
  with (root/'server.log').open('a') as log:
   def boot():
    p=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
    for _ in range(250):
     try:
      if call('/healthz')[0]==200:return p
     except OSError:pass
     if p.poll() is not None:break
     time.sleep(.1)
    if p.poll() is None:p.terminate();p.wait(10)
    print((root/'server.log').read_text()[-12000:],file=sys.stderr)
    raise AssertionError('renderer readiness')
   def stop(p):p.terminate();p.wait(20)
   server=boot()
   try:
    js(prefix,{'title':'Single-key metatile fixture','clone_configured':False},'POST')
    draft={'title':'Single-key metatile fixture','sources':[{'kind':'catalog','id':t['id'],'source_id':'fixture','table_id':t['id']}for t in tables],'nodes':[{'kind':'layer','id':id,'title':id,'source_id':table,'style':styles[id],'min_zoom':0,'max_zoom':22}for id,table in [('park','parks'),('point','points')]]}
    rev=js(prefix,draft,'PUT')['revision'];summary=js(prefix+'/tegola/prepare',{'revision':rev,'cache_maxzoom':14},'POST');assert summary['compile_ready'] and not summary['active'],summary
    m=summary['map'];manifest=json.loads((root/'export'/project/m/'export.json').read_text());raw=b''
    # Use the real compiler projection SQL to construct standard MVT, then
    # the production offline loader verifies manifest, byte hash and schema.
    for g in manifest['source_manifest']['layers']:
     q=g['sql'].replace('!Z!',str(z)).replace('!X!',str(x)).replace('!Y!',str(y)).replace('!BBOX!',f'ST_TileEnvelope({z},{x},{y})').replace('!PIXEL_WIDTH!',str(width/256))
     assert '!' not in q and all(c.isalnum() or c=='_' for c in g['name'])
     raw+=bytes.fromhex(sql(f"SELECT encode(ST_AsMVT(q,'{g['name']}',4096,'geom'),'hex') FROM ({q}) q"))
    raw=gzip.compress(raw,mtime=0);assert len(raw)>20
    f=root/'cache'/m/str(z)/str(x)/str(y);f.parent.mkdir(parents=True);f.write_bytes(raw)
    f.with_name(f.name+'.rms-proof.json').write_text(json.dumps({'format':'rms-tegola-proof-v1','map':m,'key':f'{m}/{z}/{x}/{y}','z':z,'x':x,'y':y,'bytes':len(raw),'sha256':hashlib.sha256(raw).hexdigest(),'validation_profile':'rust-native-mvt-v1'}))
    before=count();act=js(prefix+'/tegola/activate',{'revision':rev,'cache_maxzoom':14,'probe':[14,5000,5000],'allow_quantized_preview':True,'offline_only':True},'POST');assert act['active'] and act['offline_only'] and count()==before
    meta2,bytes2,h=image(meta(prefix),512);oracle,_,_=image(meta(''),512)
    assert meta2.tobytes()==oracle.tobytes(),'expanded single-key label/geometry differs from aligned independent original native scene'
    assert meta2.getchannel('A').getbbox() and len(set(meta2.getdata()))>5
    for dx,dy in [(0,0),(1,0),(0,1),(1,1)]:
     actual,_,_=image(meta(prefix,crop_x=dx,crop_y=dy),256);expected=meta2.crop((dx*256,dy*256,(dx+1)*256,(dy+1)*256));assert actual.tobytes()==expected.tobytes()
     # WMS independently uses the normal XYZ path; labels may differ at
     # cross-cell collision boundaries, but active/raw oracle must match.
     source,_,_=image(wms(prefix,80008+dx,80008+dy),256);direct,_,_=image(wms('',80008+dx,80008+dy),256);assert source.tobytes()==direct.tobytes(),(dx,dy,'WMS source fidelity')
    meta4,bytes4,_=image(meta(prefix,span=4),1024);oracle4,_,_=image(meta('',span=4),1024)
    assert meta4.tobytes()==oracle4.tobytes(),'1024 expanded label/geometry differs from independent original native scene'
    for dx,dy in [(0,0),(1,1),(3,3)]:
     actual,_,_=image(meta(prefix,span=4,crop_x=dx,crop_y=dy),256);assert actual.tobytes()==meta4.crop((dx*256,dy*256,(dx+1)*256,(dy+1)*256)).tobytes()
    assert count()==before and not any((root/'ipc').iterdir())
    for request,reason in [(meta(prefix,zz=14,xx=5000,yy=5000),'tegola_metatile_multiple_keys'),(meta(prefix,xx=80000,yy=80000,span=4),'tegola_coverage')]:
     code,_,data=call(request);assert code==422 and json.loads(data)['code']==reason,(code,data)
    stop(server);server=boot();_,second,h=image(meta(prefix),512);assert second==bytes2 and h.get('X-Map-Cache')=='HIT' and count()==before and not any((root/'ipc').iterdir())
    _,fourth,h=image(meta(prefix,span=4),1024);assert fourth==bytes4 and h.get('X-Map-Cache')=='HIT' and count()==before
    # High detail regular geometry-only output: both physical z22 tiles
    # cover a real polygon crossing the seam. Compare independent original
    # GeoJSON renderer, not an encoded snap oracle. Neither point nor label
    # candidate is part of this separate saved project.
    edge='/api/projects/edge-oracle'
    js(edge,{'title':'Geometry seam','clone_configured':False},'POST')
    edge_draft={'title':'Geometry seam','sources':[draft['sources'][0]],'nodes':[draft['nodes'][0]]}
    edge_rev=js(edge,edge_draft,'PUT')['revision']
    edge_plan=js(edge+'/tegola/prepare',{'revision':edge_rev,'cache_maxzoom':22},'POST')
    assert edge_plan['compile_ready'],edge_plan
    edge_map=edge_plan['map'];edge_manifest=json.loads((root/'export'/'edge-oracle'/edge_map/'export.json').read_text())
    coords=[(22,5000*256+131,5000*256+131),(22,5000*256+132,5000*256+131)]
    for zz,xx,yy in coords:
     raw=b''
     for g in edge_manifest['source_manifest']['layers']:
      q=g['sql'].replace('!Z!',str(zz)).replace('!X!',str(xx)).replace('!Y!',str(yy)).replace('!BBOX!',f'ST_TileEnvelope({zz},{xx},{yy})').replace('!PIXEL_WIDTH!',str((2*o/2**zz)/256))
      raw+=bytes.fromhex(sql(f"SELECT encode(ST_AsMVT(q,'{g['name']}',4096,'geom'),'hex') FROM ({q}) q"))
     raw=gzip.compress(raw,mtime=0);assert len(raw)>20
     f=root/'cache'/edge_map/str(zz)/str(xx)/str(yy);f.parent.mkdir(parents=True,exist_ok=True);f.write_bytes(raw)
     f.with_name(f.name+'.rms-proof.json').write_text(json.dumps({'format':'rms-tegola-proof-v1','map':edge_map,'key':f'{edge_map}/{zz}/{xx}/{yy}','z':zz,'x':xx,'y':yy,'bytes':len(raw),'sha256':hashlib.sha256(raw).hexdigest(),'validation_profile':'rust-native-mvt-v1'}))
    edge_before=count();assert js(edge+'/tegola/activate',{'revision':edge_rev,'cache_maxzoom':22,'probe':list(coords[0]),'allow_quantized_preview':True,'offline_only':True},'POST')['active']
    images=[]
    for zz,xx,yy in coords:
     body={'layers':[{'id':'park'}],'renderer':'cpu'}
     code,h,actual=call(edge+f'/composite/{zz}/{xx}/{yy}.png',body,'POST');assert code==200,(code,actual[:1000])
     code,_,oracle=call(f'/composite/{zz}/{xx}/{yy}.png',body,'POST');assert code==200,(code,oracle[:1000])
     a=Image.open(io.BytesIO(actual)).convert('RGBA');b=Image.open(io.BytesIO(oracle)).convert('RGBA')
     assert a.tobytes()==b.tobytes() and a.getchannel('A').getbbox() and a.getchannel('A').getextrema()==(0,255),'high detail native geometry seam differs from independent original'
     images.append(a)
    assert images[0].crop((255,0,256,256)).tobytes()==images[1].crop((0,0,1,256)).tobytes(),'solid seam boundary differs'
    assert count()==edge_before and not any((root/'ipc').iterdir())
    print('TEGOLA_GEOMETRY_EDGE_PASS cap22 adjacent physical z22 native exact RGBA independent original, seam edge pixels exact, zero SQL/IPC')
    # Same exact z22 children rendered from one natural z18 parent; no
    # secondary cache or source SQL. The deliberately aligned coordinates
    # are an independent exact reference, not a general quantization claim.
    coarse=js(edge+'/tegola/prepare',{'revision':edge_rev,'cache_maxzoom':18},'POST');assert coarse['compile_ready']
    coarse_map=coarse['map'];assert coarse_map!=edge_map
    coarse_manifest=json.loads((root/'export'/'edge-oracle'/coarse_map/'export.json').read_text())
    zz=18;xx=coords[0][1]>>4;yy=coords[0][2]>>4;assert coords[1][1]>>4==xx
    raw=b''
    for g in coarse_manifest['source_manifest']['layers']:
     q=g['sql'].replace('!Z!',str(zz)).replace('!X!',str(xx)).replace('!Y!',str(yy)).replace('!BBOX!',f'ST_TileEnvelope({zz},{xx},{yy})').replace('!PIXEL_WIDTH!',str((2*o/2**zz)/256))
     raw+=bytes.fromhex(sql(f"SELECT encode(ST_AsMVT(q,'{g['name']}',4096,'geom'),'hex') FROM ({q}) q"))
    raw=gzip.compress(raw,mtime=0);assert len(raw)>20
    f=root/'cache'/coarse_map/str(zz)/str(xx)/str(yy);f.parent.mkdir(parents=True,exist_ok=True);f.write_bytes(raw)
    f.with_name(f.name+'.rms-proof.json').write_text(json.dumps({'format':'rms-tegola-proof-v1','map':coarse_map,'key':f'{coarse_map}/{zz}/{xx}/{yy}','z':zz,'x':xx,'y':yy,'bytes':len(raw),'sha256':hashlib.sha256(raw).hexdigest(),'validation_profile':'rust-native-mvt-v1'}))
    assert js(edge+'/tegola/activate',{'revision':edge_rev,'cache_maxzoom':18,'probe':[zz,xx,yy],'allow_quantized_preview':True,'offline_only':True},'POST')['active']
    for (zz,xx,yy),reference in zip(coords,images):
     code,_,data=call(edge+f'/composite/{zz}/{xx}/{yy}.png',{'layers':[{'id':'park'}],'renderer':'cpu'},'POST')
     assert code==200,(code,data[:1000]);assert Image.open(io.BytesIO(data)).convert('RGBA').tobytes()==reference.tobytes()
    assert count()==edge_before and not any((root/'ipc').iterdir())
    print('TEGOLA_GEOMETRY_OVERZOOM_EDGE_PASS cap18 one physical parent both adjacent z22 native exact independent original, zero SQL/IPC')

    print('TEGOLA_OFFLINE_EXPANDED_ORACLE_PASS exact independent aligned geometry+label 512/1024 RGBA, seven crops and WMS exact, restart PNG HIT, no source SQL/IPC, multiple-key/coverage rejects')
   finally:
    if server.poll() is None:stop(server)
    if sys.exc_info()[0]:print((root/'server.log').read_text()[-20000:],file=sys.stderr)
finally:
 sql(f'DROP SCHEMA {schema} CASCADE')
