"""Real PostGIS raw parent z14, z15–20 descendants, latent layer and fallback.
Use disposable CI database only, inspect actual spatial SQL executions.
"""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();container=sys.argv[2];O=20037508.342789244
lon,lat=37.6031,54.2031

def xy(z):return int((lon+180)/360*(1<<z)),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*(1<<z))
def stats(exact_only=False):
 sql="SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT LIKE '%pg_stat_statements%'"
 if exact_only:sql+=" AND query NOT LIKE '%ST_XMin(Box3D%'"
 return int(subprocess.check_output(['docker','exec',container,'psql','-XAt','-U','postgres','-d','map_test','-c',sql]).strip())

def call(base,path,body=None,method=None):
 req=urllib.request.Request(base+path,method=method,data=None if body is None else json.dumps(body).encode(),headers={'Content-Type':'application/json'})
 try:
  with urllib.request.urlopen(req,timeout=65) as r:return r.status,r.read()
 except urllib.error.HTTPError as e:return e.code,e.read()

def get(base,path,body=None,method=None):
 status,raw=call(base,path,body,method);assert status==200,(path,status,raw[:200]);return raw

def render(base,z,ids,fresh=False,scope=""):
 x,y=xy(z);p=f'{scope}/composite/{z}/{x}/{y}.png'
 if fresh:return get(base,p,dict(layers=[{'id':i}for i in ids],renderer='cpu',recover_sources=True,fresh=True))
 return get(base,p+'?'+urllib.parse.urlencode(dict(layers=','.join(ids),renderer='cpu')))

def alpha(png):return Image.open(io.BytesIO(png)).convert('RGBA').getchannel('A').getbbox()
with tempfile.TemporaryDirectory() as work:
 root=pathlib.Path(work)
 def layer(id,table,style,minz=0,maxz=22,visible=True):return dict(id=id,title=id,kind='postgis',dsn_env='MAP_TILE_TEST_POSTGIS_DSN',table='map_tile_test.'+table,geometry_column='geom',style=style,min_zoom=minz,max_zoom=maxz,visible=visible)
 base_style={'point':[1,0,0,1],'radius':5,'generalize':False,'feature_zoom':{'field':'tags.class','default_range':[14,20],'categories':{'detail':[16,18]}}}
 detail_style={'point':[0,0,1,1],'radius':8,'generalize':False,'label':{'field':'name','size':14}}
 layers=[layer('base','parent_base',base_style),layer('detail','parent_detail',detail_style,16,18),layer('wgs','parent_wgs84',base_style),layer('cross','parent_cross',{'stroke':[1,0,0,1],'width':4,'generalize':False},visible=False),layer('geom','parent_geom',{'fill':[0,0.7,0,0.5],'stroke':[1,0,0,1],'width':2,'generalize':False},visible=False),layer('geom_wgs','parent_geom4326',{'fill':[0,0,1,0.3],'stroke':[0,0,1,1],'width':2,'generalize':False},visible=False),layer('near','parent_near',{'stroke':[1,0,0,1],'width':4,'generalize':False},visible=False),layer('dense','parent_dense',{'point':[0,1,0,1],'radius':5,'generalize':False},visible=False)]
 # Keep hidden/off-zoom detail enabled; it must preload without painting.
 (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers,'catalog':{'sources':[{'id':'fixture','title':'Fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':'points','schema':'map_tile_test','table':'parent_base','geometry_column':'geom'},{'id':'dense','schema':'map_tile_test','table':'parent_dense','geometry_column':'geom'}]}]}}))
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
 env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0',MAP_POSTGIS_PARENT_ZOOM='14',MAP_POSTGIS_PARENT_MAX_ZOOM='20',MAP_POSTGIS_PARENT_TTL_SECS='300',MAP_POSTGIS_PARENT_DISK_DIR=str(root/'parent-cache'),MAP_POSTGIS_PARENT_DISK_MAX_MIB='16',MAP_POSTGIS_QUERY_CACHE_EPOCH='fixture-1',MAP_DISK_TILE_CACHE_MODE='off')
 with (root/'server.log').open('a+') as log:
  def boot():
   proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
   for _ in range(150):
    try:
     if call(base,'/healthz')[0]==200:return proc
    except OSError:pass
    if proc.poll() is not None:break
    time.sleep(.15)
   if proc.poll() is None:proc.terminate();proc.wait(10)
   raise AssertionError('renderer readiness')
  proc=boot()
  try:
   def health():return json.loads(get(base,'/healthz'))['postgis_query_cache']['parent']
   before=stats();parent=render(base,14,['base','detail','wgs']);after=stats();assert after-before==3,(before,after,health())
   assert parent==render(base,14,['base','wgs']) and alpha(parent)
   p=health();assert p['prefetch_sources']==1 and p['complete_blocks']==3 and p['disk']['entries']==3 and p['coverage']['complete'],p
   assert len(list((root/'parent-cache').glob('*.bin')))==3
   # Reuse cached raw data even as its visibility changes. Collect all before
   # fresh retries intentionally invalidate source blocks.
   pairs=[];before=stats()
   for z in range(15,21):
    ids=['base','detail','wgs'];data=render(base,z,ids);assert alpha(data),z;pairs.append((z,ids,data))
   assert stats()==before,(before,stats(),health())
   assert render(base,16,['detail'])!=render(base,19,['detail']) and alpha(render(base,16,['detail'])) and not alpha(render(base,19,['detail']))
   assert stats()==before,(before,stats(),health())
   # WMS same child footprint, no database access while source blocks are live.
   z=18;x,y=xy(z);sz=2*O/(1<<z);bbox=[-O+x*sz,O-(y+1)*sz,-O+(x+1)*sz,O-y*sz]
   q=dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,bbox)),WIDTH=256,HEIGHT=256,STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',LAYERS='base,detail,wgs',renderer='cpu')
   wms=get(base,'/wms?'+urllib.parse.urlencode(q));assert alpha(wms);assert stats()==before,(before,stats(),health())
   # Cold process: valid raw blocks live on disk, not a PNG or RAM cache.
   proc.terminate();proc.wait(10);proc=boot();before=stats()
   assert health()['ram_entries']==0 and health()['disk']['entries']==3,health()
   for z,ids,data in pairs:assert render(base,z,ids)==data,('restart PNG mismatch',z)
   assert get(base,'/wms?'+urllib.parse.urlencode(q))==wms
   assert stats()==before and health()['loads_started']==0 and health()['disk']['hits']>=3,health()
   for z,ids,data in pairs:assert render(base,z,ids,True)==data,('fresh PNG mismatch',z)
   assert stats()>before
   # Ordinary native crossings, hole exclusion and multi-geometries now
   # have a conservative 2D GEOS proof, not rounded GeoJSON clipping.
   ids=['cross','geom','geom_wgs'];before=stats();prev=health();cross=render(base,18,ids);after=stats();current=health()
   assert alpha(cross) and after-before==3 and current['loads_started']-prev['loads_started']==3 and current['complete_blocks']-prev['complete_blocks']==3,(before,after,prev,current)
   assert current['native_geometry_proofs']-prev['native_geometry_proofs']>=11 and current['fallbacks']==prev['fallbacks'],current
   before=stats();cross17=render(base,17,ids);assert alpha(cross17) and stats()==before
   crossq={**q,'LAYERS':','.join(ids)};cross_wms=get(base,'/wms?'+urllib.parse.urlencode(crossq));assert stats()==before
   # Cold process must reuse the persisted native EWKB plus renderer JSON.
   proc.terminate();proc.wait(10);proc=boot();before=stats();assert health()['ram_entries']==0
   assert render(base,18,ids)==cross and render(base,17,ids)==cross17 and get(base,'/wms?'+urllib.parse.urlencode(crossq))==cross_wms
   assert stats()==before and health()['loads_started']==0 and health()['disk']['hits']>=3,health()
   exact=render(base,18,ids,True);assert exact==cross and render(base,17,ids,True)==cross17
   # WMS blends individually rendered layers, whereas XYZ composite has a
   # different blend pipeline. Compare the same WMS request against direct
   # SQL with the parent band moved beyond z18 (same canonical ordering).
   # A fresh process has no derived RAM PNG or source-query entries.
   proc.terminate();proc.wait(10);env['MAP_POSTGIS_PARENT_ZOOM']='20';proc=boot()
   assert health()['parent_zoom']==20 and health()['ram_entries']==0,health()
   before=stats();before_exact=stats(True)
   exact_wms=get(base,'/wms?'+urllib.parse.urlencode(crossq))
   assert alpha(exact_wms) and exact_wms==cross_wms,'crossing cached WMS/direct-SQL WMS complete PNG bytes'
   assert stats()-before==3 and stats(True)-before_exact==3 and health()['loads_started']==0 and health()['hits']==0,(before,stats(),before_exact,stats(True),health())
   proc.terminate();proc.wait(10);env['MAP_POSTGIS_PARENT_ZOOM']='14';proc=boot()
   print('PARENT NATIVE CROSSING PASS: 3 parent spatial reads, zero child SQL at z17/18 and WMS; cold disk restart zero SQL; direct-SQL XYZ exact PNG bytes and independent WMS 3 exact child SQLs, exact complete WMS PNG bytes')
   # Boundary-only uncertainty and parent density remain exact SQL fallbacks.
   for name in ('near','dense'):
    before=stats(True);previous=health();cached=render(base,18,[name]);after=stats(True);current=health();assert alpha(cached),(name,current)
    assert after-before==1,(name,before,after,current)
    assert current['loads_started']==previous['loads_started']+1 and current['fallbacks']==previous['fallbacks']+1,(name,previous,current)
    assert current['complete_blocks']==previous['complete_blocks']+(name=='near'),(name,previous,current)
    if name=='dense':
     before=stats(True);previous=health();assert render(base,18,[name])==cached;current=health()
     assert stats(True)-before==1 and current['loads_started']==previous['loads_started'] and current['cooldown_skips']>previous['cooldown_skips'] and current['fallbacks']==previous['fallbacks']+1 and current['complete_blocks']==previous['complete_blocks'],(previous,current)
     log.seek(0);assert 'postgis_budget' in log.read() and 'selected_features=8001' in pathlib.Path(root/'server.log').read_text()
    assert cached==render(base,18,[name],True)
   assert health()['fallbacks']>=2,health()
   # Project scope identity, inherited typed filter, latent visibility and paint revision.
   scope='/api/projects/parent-style'
   def obj(path,body=None,method=None):return json.loads(get(base,path,body,method))
   def project_health():return obj(scope+'/healthz')['postgis_query_cache']['parent']
   def node(id,value,point,low=16,high=18):return {'kind':'layer','id':id,'title':id,'source_id':'source','filter':{'op':'eq','column':'id','value':value},'min_zoom':low,'max_zoom':high,'style':{'point':point,'radius':7,'generalize':False}}
   draft={'title':'Parent revision','sources':[{'kind':'catalog','id':'source','source_id':'fixture','table_id':'points'}],'nodes':[node('a','b',[1,0,0,1])]}
   obj(scope,{'title':'Parent revision','clone_configured':False},'POST');obj(scope,draft,'PUT')
   before=stats();assert not alpha(render(base,14,['a'],scope=scope));assert stats()-before==1,project_health()
   before=stats();red=render(base,18,['a'],scope=scope);assert alpha(red) and stats()==before
   draft['nodes'][0]['style']['point']=[0,1,0,1];obj(scope,draft,'PUT');assert project_health()['coverage']['complete'];green=render(base,18,['a'],scope=scope)
   assert red!=green and alpha(green) and stats()==before,project_health()
   draft['nodes'][0]['filter']['value']='a';obj(scope,draft,'PUT');assert not project_health()['coverage']['complete'] and project_health()['coverage']['layers'][0]['status']=='pending';before=stats();changed=render(base,18,['a'],scope=scope)
   assert alpha(changed) and changed!=green and stats()-before==1,project_health()
   draft['nodes'].append(node('b','c',[0,0,1,1],17,20));active=obj(scope,draft,'PUT');plan=project_health()['coverage'];assert not plan['complete'] and {r['id']:r['status'] for r in plan['layers']}=={'a':'ready','b':'pending'},plan;before=stats()
   assert not alpha(render(base,14,['a','b'],scope=scope));assert stats()-before==1 and project_health()['coverage']['complete'],project_health()
   before=stats();both=render(base,18,['a','b'],scope=scope);assert alpha(both) and stats()==before
   # Managed drawing changes have their own immutable revision and must not
   # invalidate an unrelated PostGIS block or reuse an old drawing scene.
   draw='draw-'+'d'*16
   created=obj(scope+'/drawings',{'id':draw,'title':'Independent drawing','geometry':'point','expected_revision':active['revision']},'POST')
   assert created['revision']!=active['revision'] and project_health()['coverage']['complete'],project_health()
   empty=render(base,18,['a','b',draw],scope=scope);assert empty==both and stats()==before
   edit={'expected_revision':created['revision'],'expected_data_revision':0,'feature':{'type':'Point','coordinates':[37.6028,54.2028]},'name':'Independent','note':'Test'}
   edited=obj(scope+'/drawings/'+draw+'/features',edit,'POST');assert edited['revision']!=created['revision']
   assert call(base,scope+'/drawings/'+draw+'/features',edit,'POST')[0]==409
   rendered=render(base,18,['a','b',draw],scope=scope);assert rendered!=empty and alpha(rendered) and stats()==before,project_health()
   assert project_health()['coverage']['complete'] and render(base,18,['a','b'],scope=scope)==both
   # A drawing-only project has no PostGIS source and should retain its
   # normal derived PNG cache even when parent blocks are enabled globally.
   pure='/api/projects/parent-drawing-only';pactive=obj(pure,{'title':'Drawing only','clone_configured':False},'POST')
   pcreated=obj(pure+'/drawings',{'id':draw,'title':'Local drawing','geometry':'point','expected_revision':pactive['revision']},'POST')
   pedit=dict(edit,expected_revision=pcreated['revision']);obj(pure+'/drawings/'+draw+'/features',pedit,'POST')
   x,y=xy(18);url=base+pure+f'/composite/18/{x}/{y}.png?layers={draw}&renderer=cpu'
   with urllib.request.urlopen(url,timeout=60) as response:first=response.read();assert response.headers.get('X-Map-Cache')=='MISS'
   with urllib.request.urlopen(url,timeout=60) as response:assert response.read()==first and response.headers.get('X-Map-Cache')=='HIT'
   assert alpha(first) and stats()==before
   print('PARENT / DRAWING PASS: drawing revision changes PNG without PostGIS spatial query; raw coverage retained; drawing-only PNG cache still hits')
   cleared=obj(scope+'/query-cache/clear/a',{},'POST');assert cleared['complete'] and cleared['parent_blocks_removed']>=2,cleared
   invalidated=project_health()['coverage'];assert invalidated and not invalidated['complete'] and all(row['status']=='pending' and row['reason']=='source_refreshed' for row in invalidated['layers']),invalidated
   # Refresh must fence the old source generation across restart, even though
   # style is unchanged and previous filter variants were persisted.
   proc.terminate();proc.wait(10);proc=boot();before=stats();assert render(base,18,['a','b'],scope=scope)==both;assert stats()-before==2,project_health()
   proc.terminate();proc.wait(10);proc=boot();before=stats();assert render(base,18,['a','b'],scope=scope)==both and stats()==before,project_health()
   assert project_health()['disk']['hits']>=2 and project_health()['loads_started']==0,project_health()
   # Explicit source-data epoch rotation must miss independently of paint rev.
   proc.terminate();proc.wait(10);env['MAP_POSTGIS_QUERY_CACHE_EPOCH']='fixture-2';proc=boot();before=stats();assert render(base,18,['a','b'],scope=scope)==both;assert stats()-before==2,project_health()
   # Live coverage cannot remain ready after original source TTL expires.
   proc.terminate();proc.wait(10);time.sleep(2.2);env['MAP_POSTGIS_PARENT_TTL_SECS']='2';proc=boot();before=stats()
   assert not alpha(render(base,14,['a','b'],scope=scope));assert stats()-before==2 and project_health()['coverage']['complete'],project_health()
   time.sleep(2.2);before=stats();expired=project_health()['coverage'];assert not expired['complete'] and all(row['status']=='pending' and row['reason']=='expired' for row in expired['layers']),expired
   assert stats()==before;assert render(base,18,['a','b'],scope=scope)==both and stats()-before==2,project_health()
   # Fairness: nine dense/distinct deferred aliases precede one valid latent
   # source and an enabled active source not in the paint list. No source
   # may starve a later eligible layer, even though no layer is painted.
   proc.terminate();proc.wait(10);env['MAP_POSTGIS_PARENT_TTL_SECS']='300';proc=boot()
   fair='/api/projects/parent-fair';sources=[];nodes=[]
   for i in range(9):
    alias=f'd{i}';sources.append({'kind':'catalog','id':alias,'source_id':'fixture','table_id':'dense'});nodes.append({'kind':'layer','id':alias,'title':alias,'source_id':alias,'min_zoom':16,'max_zoom':20,'style':{'point':[1,0,0,1],'radius':2}})
   for id,low in [('good',16),('active',14)]:
    sources.append({'kind':'catalog','id':id,'source_id':'fixture','table_id':'points'});nodes.append({'kind':'layer','id':id,'title':id,'source_id':id,'min_zoom':low,'max_zoom':20,'style':{'point':[0,0,1,1],'radius':5}})
   obj(fair,{'title':'Fair coverage','clone_configured':False},'POST');obj(fair,{'title':'Fair coverage','sources':sources,'nodes':nodes},'PUT')
   def fair_health():return obj(fair+'/healthz')['postgis_query_cache']['parent']
   for _ in range(4):
    prev=fair_health();assert not alpha(render(base,14,['good'],scope=fair));now=fair_health()
    assert now['prefetch_sources']-prev['prefetch_sources']<=8,now
    statuses={r['id']:r['status'] for r in now['coverage']['layers']};assert len(statuses)==11 and not now['coverage']['complete'],now
    if statuses['good']==statuses['active']=='ready':break
   else:raise AssertionError(('later eligible layers starved',fair_health()))
   assert any(statuses[f'd{i}']=='fallback' for i in range(9)),statuses
   before=stats();assert alpha(render(base,18,['good','active'],scope=fair));assert stats()==before,fair_health()
   print('PARENT COVERAGE PASS: live epoch/TTL invalidation; bounded dense cooldown; later latent and active-not-painted source reached behind nine dense aliases')
   print('DURABLE PARENT CACHE PASS: cold disk restart zero SQL and exact PNG/WMS; paint-only save zero SQL; filter/new hidden layer load; durable refresh generation and epoch rotation')
   print('PARENT CACHE PASS: three full native blocks including latent z16–18 layer; zero spatial SELECTs at z15–20 and WMS; byte-exact fresh PNG; ambiguous boundary and dense block fallback',health())
   # Final PNG lineage through the real saved Studio POST with all 39 leaves.
   proc.terminate();proc.wait(10);env.update(MAP_POSTGIS_QUERY_CACHE_TTL_SECS='30',MAP_POSTGIS_QUERY_CACHE_MODE='read-write',MAP_POSTGIS_PARENT_TTL_SECS='30',MAP_POSTGIS_QUERY_CACHE_EPOCH='final-png-test')
   proc=boot()
   final='/api/projects/parent-final-png'
   active_node=node('a','b',[1,0,0,1])
   dormant=[node('hidden'+str(i),'b',[0,0,0,0],21,22) for i in range(38)]
   final_draft={'title':'Final PNG lineage','sources':[{'kind':'catalog','id':'source','source_id':'fixture','table_id':'points'}],'nodes':[active_node,*dormant]}
   obj(final,{'title':'Final PNG lineage','clone_configured':False},'POST');obj(final,final_draft,'PUT')
   xx,yy=xy(18);path=final+f'/composite/18/{xx}/{yy}.png'
   body={'layers':[{'id':'a'},*[{'id':n['id']} for n in dormant]],'renderer':'cpu','recover_sources':True}
   def final_tile(body=body,path=path,prefetch=False):
    request=urllib.request.Request(base+path,data=json.dumps(body).encode(),headers={'Content-Type':'application/json',**({'X-Map-Prefetch':'1'} if prefetch else {})})
    with urllib.request.urlopen(request,timeout=60) as response:
     assert response.headers.get('X-Map-Partial') is None
     return response.read(),response.headers.get('X-Map-Cache')
   # Speculative saved PNG with a cold native source under explicitly eager
   # parent policy. It must start exactly one direct spatial SELECT, not
   # lose admission context in the spawned source and start a parent probe.
   prefetch='/api/projects/parent-directional-prefetch'
   obj(prefetch,{'title':'Directional source proof','clone_configured':False},'POST')
   obj(prefetch,{'title':'Directional source proof','sources':final_draft['sources'],'nodes':[active_node]},'PUT')
   ppath=prefetch+f'/composite/18/{xx}/{yy}.png';pbody={'layers':[{'id':'a'}],'renderer':'cpu','recover_sources':True}
   def phealth():return obj(prefetch+'/healthz')['postgis_query_cache']['parent']
   initial=phealth();assert initial['interactive_policy']=='eager' and initial['loads_started']==0,initial
   before=stats();before_exact=stats(True)
   ppng,hit=final_tile(pbody,ppath,True);assert hit=='MISS' and alpha(ppng)
   after=phealth();assert after['loads_started']==0 and after['background_started']==0,after
   assert stats()-before==1 and stats(True)-before_exact==1,(before,stats(),before_exact,stats(True))
   before=stats();assert final_tile(pbody,ppath)==(ppng,'HIT') and stats()==before
   assert final_tile({**pbody,'fresh':True},ppath)==(ppng,'MISS')
   print('PREFETCH PARENT CONTEXT PASS: eager policy, cold native source one direct SELECT/zero parent probes, visible HIT and fresh PNG byte parity')
   saved,hit=final_tile();assert hit=='MISS' and alpha(saved)
   before=stats();assert final_tile()==(saved,'HIT') and stats()==before
   override={**body,'layers':[{'id':'a','style':{'point':[0,0,1,1],'radius':7,'generalize':False}},*body['layers'][1:]]}
   draft_png,hit=final_tile(override);assert hit=='MISS' and draft_png!=saved and final_tile()==(saved,'HIT')
   active_node['style']['point']=[0,1,0,1];obj(final,final_draft,'PUT')
   green,hit=final_tile();assert hit=='MISS' and green!=saved and final_tile()==(green,'HIT')
   # Project drawing revision changes the same complete composition key.
   active=obj(final)
   created=obj(final+'/drawings',{'id':draw,'title':'Independent drawing','geometry':'point','expected_revision':active['revision']},'POST')
   drawing_body={**body,'layers':[*body['layers'],{'id':draw}]}
   blank,hit=final_tile(drawing_body);assert hit=='MISS' and blank==green
   assert final_tile(drawing_body)==(blank,'HIT')
   obj(final+'/drawings/'+draw+'/features',dict(edit,expected_revision=created['revision']),'POST')
   painted,hit=final_tile(drawing_body);assert hit=='MISS' and painted!=blank
   assert final_tile(drawing_body)==(painted,'HIT')
   # Reopen saved project on disk-backed server, then full cold restart.
   proc.terminate();proc.wait(10);env.update(MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_DIR=str(root/'final-png-cache'),MAP_DISK_TILE_CACHE_EPOCH='fixture-final',MAP_DISK_TILE_CACHE_TTL_SECS='60',MAP_DISK_TILE_CACHE_MAX_MIB='16')
   proc=boot();assert final_tile()==(green,'MISS');assert final_tile()==(green,'HIT')
   # Re-saving the exact stored draft (e.g. user clicks Apply twice) must
   # retain the revision and the persisted PNG. No SQL or rendering needed.
   current=obj(final);before=stats()
   same=obj(final,current['active'],'PUT')
   assert same['revision']==current['revision'],(same['revision'],current['revision'])
   assert final_tile()==(green,'HIT') and stats()==before
   print('FINAL NO-OP SAVE PASS: same revision and disk PNG hit, zero SQL')
   proc.terminate();proc.wait(10);proc=boot();before=stats();assert final_tile()==(green,'HIT') and stats()==before
   # Identical untouched source stamp across restart: only original parent
   # deadline (30s, not disk's 60s) can invalidate this retained PNG.
   time.sleep(30.5)
   proc.terminate();proc.wait(10);proc=boot();assert final_tile()==(green,'MISS');assert final_tile()==(green,'HIT')
   def sql(query):return subprocess.check_output(['docker','exec',container,'psql','-XAt','-U','postgres','-d','map_test','-c',query]).decode().strip()
   original_geom=sql("SELECT encode(ST_AsEWKB(geom),'hex') FROM map_tile_test.parent_base WHERE id='b'")
   assert original_geom and all(c in '0123456789abcdef' for c in original_geom)
   try:
    sql("UPDATE map_tile_test.parent_base SET geom=ST_Translate(geom,30,30) WHERE id='b'")
    obj(final+'/query-cache/clear/a',{},'POST')
    changed,hit=final_tile();assert hit=='MISS' and changed!=green
    assert final_tile()==(changed,'HIT')
    # Durable source generation prevents stale green bytes across restart.
    proc.terminate();proc.wait(10);proc=boot();assert final_tile()[0]==changed
    assert final_tile()==(changed,'HIT')
    exact,hit=final_tile({**body,'fresh':True});assert hit=='MISS' and exact==changed
    assert final_tile()==(changed,'MISS') and final_tile()==(changed,'HIT')
   finally:
    sql("UPDATE map_tile_test.parent_base SET geom=ST_GeomFromEWKB(decode('"+original_geom+"','hex')) WHERE id='b'")
   print('FINAL PNG LINEAGE PASS: saved 39-leaf POST RAM/DISK hits; draft isolation, style save, source clear actual changed geometry, cold disk persistence and parent TTL expiry, fresh bypass')
   # The launcher-attested imported generation is a new schema on import,
   # not mutable external DB data: final TTL can survive the short raw exact
   # query retention, but only with matching alias/schema/role/pointer.
   proc.terminate();proc.wait(10)
   generation='12ab34cd56ef7890';schema='map_region_'+generation;pointer=root/'active-generation'
   pointer.write_text(generation+'\n')
   sql(f"CREATE SCHEMA {schema}; CREATE TABLE {schema}.planet_osm_point AS SELECT id,name,tags,geom AS way,repeat('x',1200000) AS payload FROM map_tile_test.parent_base; GRANT USAGE ON SCHEMA {schema} TO map_reader; GRANT SELECT ON {schema}.planet_osm_point TO map_reader")
   try:
    config=json.loads((root/'config.json').read_text())
    config['catalog']['sources'].append({'id':'regional','title':'Static fixture','dsn_env':'MAP_REGION_DSN','tables':[{'id':'points','schema':schema,'table':'planet_osm_point','geometry_column':'way'}]})
    (root/'config.json').write_text(json.dumps(config))
    env.update(MAP_REGION_DSN=env['MAP_TILE_TEST_POSTGIS_DSN'],MAP_POSTGIS_FINAL_STATIC_GENERATION=generation,MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_POSTGIS_PARENT_ZOOM='20',MAP_POSTGIS_QUERY_CACHE_TTL_SECS='2',MAP_POSTGIS_QUERY_CACHE_GLOBAL_MIB='4',MAP_POSTGIS_QUERY_CACHE_SCOPE_MIB='1',MAP_POSTGIS_QUERY_CACHE_SOURCE_MIB='1',MAP_POSTGIS_SCENE_CACHE_MIB='0',MAP_POSTGIS_EXACT_DISK='1',MAP_POSTGIS_EXACT_DISK_DIR=str(root/'exact-cache'),MAP_POSTGIS_EXACT_DISK_MAX_MIB='unlimited',MAP_POSTGIS_EXACT_DISK_RESERVE_MIB='256',MAP_POSTGIS_EXACT_DISK_TTL_SECS='60',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json')
    proc=boot()
    imported='/api/projects/imported-final-png'
    obj(imported,{'title':'Generation cache','clone_configured':False},'POST')
    obj(imported,{'title':'Generation cache','sources':[{'kind':'catalog','id':'source','source_id':'regional','table_id':'points'}],'nodes':[node('a','b',[1,0,0,1],low=14,high=22)]},'PUT')
    ipath=imported+f'/composite/18/{xx}/{yy}.png';ibody={'layers':[{'id':'a'}],'renderer':'cpu','recover_sources':True}
    static,hit=final_tile(ibody,ipath);assert hit=='MISS' and alpha(static)
    raw=json.loads(get(base,imported+'/healthz'))['postgis_query_cache']
    assert raw['entries']==0 and raw['exact_disk']['writes']>=1,raw
    draft={**ibody,'layers':[{'id':'a','style':{'point':[0,0,1,1],'radius':7,'generalize':False}}]}
    before=stats();blue,hit=final_tile(draft,ipath);assert hit=='MISS' and blue!=static and stats()==before
    assert json.loads(get(base,imported+'/healthz'))['postgis_query_cache']['exact_disk']['hits']>=1
    # Correlate a cold miss, actual admission and warm hit WITHIN one process;
    # diagnostic keys are intentionally process salted, never persistent file names.
    before=stats();assert final_tile(ibody,ipath)==(static,'HIT') and stats()==before
    # Visit a neighboring tile and a different scale, then return to the
    # identical saved XYZ. The final hit must not invoke SQL at all.
    neighbor=imported+f'/composite/18/{xx+1}/{yy}.png'
    parent_view=imported+f'/composite/17/{xx//2}/{yy//2}.png'
    final_tile(ibody,neighbor);final_tile(ibody,parent_view)
    before=stats();assert final_tile(ibody,ipath)==(static,'HIT') and stats()==before
    def read_events():
     log.seek(0)
     return [json.loads(line)['fields'] for line in log if line.startswith('{') and 'map_observability' in line]
    proc.terminate();proc.wait(10);first_events=read_events()
    proc=boot();before=stats()
    assert final_tile(draft,ipath)==(blue,'MISS') and stats()==before
    time.sleep(2.5);before=stats();assert final_tile(ibody,ipath)==(static,'HIT') and stats()==before
    second_events=read_events()[len(first_events):]
    def viewport(e):
     return (e.get('tile_z'),e.get('tile_x'),e.get('tile_y'),e.get('tile_span'))==(18,xx,yy,1)
    first_lookup=[e for e in first_events if e.get('message')=='composite_cache_lookup' and viewport(e)]
    second_lookup=[e for e in second_events if e.get('message')=='composite_cache_lookup' and viewport(e)]
    for lookups in (first_lookup,second_lookup):
     assert any(e.get('reason')=='draft_override' and e.get('outcome')=='bypass' and e.get('key_id')==0 for e in lookups),lookups[-5:]
    missed=next(e for e in first_lookup if e.get('outcome')=='miss' and e.get('key_id'))
    key_id=missed['key_id']
    components=('project_id','scope_id','selection_id','options_id','source_stamp_id')
    assert all(missed[k] for k in components),missed
    assert all(e.get(k)==missed[k] for e in first_lookup if e.get('key_id')==key_id for k in components)
    assert any(e.get('key_id')==key_id and e.get('outcome')=='hit' and e.get('lineage')=='immutable_generation' and e.get('cache_level')=='disk' for e in first_lookup),first_lookup[-5:]
    assert any(e.get('message')=='composite_cache_admission' and e.get('key_id')==key_id and e.get('reason')=='stored' and viewport(e) for e in first_events)
    assert any(e.get('key_id') not in (0,key_id) and e.get('outcome')=='hit' and e.get('lineage')=='immutable_generation' and e.get('cache_level')=='disk' for e in second_lookup),second_lookup[-5:]
    assert any(e.get('message')=='postgis_raw_cache_admission' and e.get('reason')=='source_quota' and e.get('payload_bytes',0)>e.get('source_limit',0) for e in first_events)
    for events in (first_events,second_events):
     assert any(e.get('message')=='layer_stage' and e.get('stage')=='postgis_source' and e.get('outcome')=='exact_disk_hit' for e in events)
    print('EXACT MANAGED DISK PASS: raw over RAM quota, draft recolor and cold restart zero SQL, unlimited reserve enabled; cache diagnostics confirmed')
    # Exact disk remains primary even when speculative parent coverage is OFF.
    # Draft paint overrides deliberately bypass final PNG, so SQL counters
    # prove actual raw read-through. Over-RAM bytes force exact disk.
    from concurrent.futures import ThreadPoolExecutor
    import hashlib
    proc.terminate();proc.wait(10)
    env.update(MAP_POSTGIS_PARENT_ZOOM='off',MAP_POSTGIS_EXACT_DISK_TTL_SECS='unlimited',MAP_DISK_TILE_CACHE_MODE='off',MAP_POSTGIS_EXACT_DISK_DIR=str(root/'exact-only'))
    proc=boot();before=stats()
    with ThreadPoolExecutor(max_workers=4) as executor:
     results=list(executor.map(lambda _:final_tile(draft,ipath),range(4)))
    assert all(png==blue and hit=='MISS' for png,hit in results),results
    assert stats()-before==1,(before,stats())
    exact_only=json.loads(get(base,imported+'/healthz'))['postgis_query_cache']
    assert exact_only['entries']==0 and exact_only['exact_disk']['enabled'] and exact_only['exact_disk']['writes']==1 and exact_only['exact_disk']['hits']>=3,exact_only
    assert exact_only['exact_disk']['disk']['max_entries'] is None,exact_only
    other=imported+f'/composite/18/{xx+1}/{yy}.png'
    before=stats();other_png,hit=final_tile(draft,other);assert hit=='MISS' and stats()-before==1
    before=stats();assert final_tile(draft,ipath)==(blue,'MISS') and final_tile(draft,other)==(other_png,'MISS') and stats()==before
    proc.terminate();proc.wait(10)
    # Age only our disposable, checksum-valid records beyond the old 24h
    # cap; immutable generation must not treat the RAM clock as source TTL.
    records=list((root/'exact-only').glob('*/*/*.exact.bin'));assert len(records)==2,records
    for record in records:
     buf=record.read_bytes();raw=(int(time.time()*1000)-172800000).to_bytes(8,'little')+buf[40:]
     name=record.name.encode();record.write_bytes(hashlib.sha256(len(name).to_bytes(8,'little')+name+raw).digest()+raw)
    proc=boot();before=stats()
    assert final_tile(draft,ipath)==(blue,'MISS') and final_tile(draft,other)==(other_png,'MISS') and stats()==before
    obj(imported+'/query-cache/clear/a',{},'POST')
    before=stats();assert final_tile(draft,ipath)==(blue,'MISS') and stats()-before==1
    print('EXACT PRIMARY PASS: parent OFF, four concurrent over-RAM identical requests one SQL/write, pan return and 48h cold restart exact PNG/zero SQL, source refresh one SQL')
    # The complete immutable PNG also has a persistent exact-only lineage
    # when parent probes are OFF. A raw/style return uses the same generation;
    # explicit source refresh must rotate BOTH raw and final identity.
    proc.terminate();proc.wait(10)
    previous_png_dir=env['MAP_DISK_TILE_CACHE_DIR']
    env.update(MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_DIR=str(root/'exact-only-png'))
    proc=boot();before=stats()
    assert final_tile(ibody,ipath)==(static,'MISS') and stats()==before
    assert final_tile(ibody,ipath)==(static,'HIT') and stats()==before
    proc.terminate();proc.wait(10);proc=boot();before=stats()
    assert final_tile(ibody,ipath)==(static,'HIT') and stats()==before
    obj(imported+'/query-cache/clear/a',{},'POST')
    before=stats();assert final_tile(ibody,ipath)==(static,'MISS') and stats()-before==1
    assert final_tile(ibody,ipath)==(static,'HIT')
    proc.terminate();proc.wait(10);proc=boot();before=stats()
    assert final_tile(ibody,ipath)==(static,'HIT') and stats()==before
    print('EXACT-ONLY FINAL PNG PASS: parent OFF, immutable saved PNG restart zero SQL, source clear one SQL and persistent new final identity')
    # Exact disk is globally enabled but MUST NOT grant external mutable
    # sources managed lifetime or suppress their explicit legacy PNG clear.
    external,hit=final_tile();assert hit=='MISS'
    assert final_tile()==(external,'HIT')
    obj(final+'/query-cache/clear/a',{},'POST')
    assert final_tile()==(external,'MISS')
    assert final_tile()==(external,'HIT')
    time.sleep(2.5)
    assert final_tile()==(external,'MISS')
    print('MUTABLE LEGACY WITH MANAGED-EXACT ENABLED PASS: explicit source clear and actual 2s raw TTL expire external PNG')
    # Managed z14 parent survives a cold process and a source timestamp older
    # than all finite raw TTLs, without exact-disk/PNG reuse hiding a SQL call.
    proc.terminate();proc.wait(10)
    previous_parent_dir=env['MAP_POSTGIS_PARENT_DISK_DIR'];previous_parent_quota=env['MAP_POSTGIS_PARENT_DISK_MAX_MIB'];previous_parent_ttl=env['MAP_POSTGIS_PARENT_TTL_SECS']
    env.update(MAP_POSTGIS_PARENT_ZOOM='14',MAP_POSTGIS_PARENT_MAX_ZOOM='22',MAP_POSTGIS_PARENT_DISK_DIR=str(root/'durable-parent'),MAP_POSTGIS_PARENT_DISK_MAX_MIB='unlimited',MAP_POSTGIS_PARENT_TTL_SECS='1',MAP_POSTGIS_EXACT_DISK='0',MAP_DISK_TILE_CACHE_MODE='off')
    proc=boot();before=stats();parent_children={}
    # Warm the visible canonical z14 parent itself. Descendants must not
    # issue even their first spatial SQL after this one complete source read.
    zx,zy=xy(14);parent_path=imported+f'/composite/14/{zx}/{zy}.png'
    parent_png,hit=final_tile(draft,parent_path);assert hit=='MISS' and alpha(parent_png),('z14 seed',hit)
    assert stats()-before==1,(before,stats(),'z14 seed')
    seeded=stats()
    for z in (15,16,17,18,19,20,22):
     zx,zy=xy(z);p=imported+f'/composite/{z}/{zx}/{zy}.png'
     png,hit=final_tile(draft,p);assert hit=='MISS' and alpha(png),(z,hit)
     parent_children[p]=png
    assert stats()==seeded,(seeded,stats(),'z14 children')
    assert json.loads(get(base,imported+'/healthz'))['postgis_query_cache']['parent']['complete_blocks']==1
    proc.terminate();proc.wait(10)
    parent_records=list((root/'durable-parent').glob('*/*/*.managed.bin'));assert len(parent_records)==1,parent_records
    record=parent_records[0];buf=record.read_bytes();raw=(int(time.time()*1000)-172800000).to_bytes(8,'little')+buf[40:]
    name=record.name.encode();record.write_bytes(hashlib.sha256(len(name).to_bytes(8,'little')+name+raw).digest()+raw)
    env['MAP_POSTGIS_PARENT_ZOOM']='14,16,20'
    proc=boot();before=stats()
    for p,png in parent_children.items():assert final_tile(draft,p)==(png,'MISS')
    assert stats()==before,(before,stats())
    proc.terminate();proc.wait(10);env['MAP_POSTGIS_PARENT_ZOOM']='off';proc=boot();before=stats()
    for p,png in parent_children.items():assert final_tile(draft,p)==(png,'MISS')
    assert stats()-before==len(parent_children),(before,stats())
    proc.terminate();proc.wait(10);env['MAP_POSTGIS_PARENT_ZOOM']='14';proc=boot()
    obj(imported+'/query-cache/clear/a',{},'POST');before=stats()
    assert final_tile(draft,ipath)==(parent_children[ipath],'MISS') and stats()-before==1
    print('MANAGED PARENT DURABLE PASS: visible z14 seed one SQL and complete block serves z15–22 original and 48h cold restart across bands with exact direct-SQL PNG/zero SQL; explicit refresh one SQL')
    proc.terminate();proc.wait(10)
    env.update(MAP_POSTGIS_PARENT_DISK_DIR=previous_parent_dir,MAP_POSTGIS_PARENT_DISK_MAX_MIB=previous_parent_quota,MAP_POSTGIS_PARENT_TTL_SECS=previous_parent_ttl,MAP_POSTGIS_EXACT_DISK='1')
    proc=boot()
    # Restore prior test policy for the independent final-PNG lineage checks.
    proc.terminate();proc.wait(10)
    env.update(MAP_POSTGIS_PARENT_ZOOM='20',MAP_POSTGIS_EXACT_DISK_TTL_SECS='60',MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_DIR=previous_png_dir,MAP_POSTGIS_EXACT_DISK_DIR=str(root/'exact-cache'))
    proc=boot()
    # Persistent source revision, not the process-local invalidation counter,
    # identifies the refreshed complete tile after a second cold restart.
    obj(imported+'/query-cache/clear/a',{},'POST')
    assert final_tile(ibody,ipath)==(static,'MISS')
    assert final_tile(ibody,ipath)==(static,'HIT')
    proc.terminate();proc.wait(10);proc=boot();before=stats()
    assert final_tile(ibody,ipath)==(static,'HIT') and stats()==before
    # Another generation is already active. Old process must not serve its
    # formerly cached completed image even though the old schema still exists.
    pointer.write_text('fedcba9876543210\n')
    assert final_tile(ibody,ipath)==(static,'MISS')
    assert final_tile(ibody,ipath)==(static,'MISS')
    # A source-confirmed missing relation in a valid generation is partial,
    # never admitted to final PNG cache; repeat must remain a partial MISS.
    pointer.write_text(generation+'\n')
    obj(imported+'/query-cache/clear/a',{},'POST')
    sql(f'DROP TABLE {schema}.planet_osm_point')
    for _ in range(2):
     req=urllib.request.Request(base+ipath,data=json.dumps(ibody).encode(),headers={'Content-Type':'application/json'})
     with urllib.request.urlopen(req,timeout=60) as response:
      assert response.headers.get('X-Map-Partial')=='true' and response.headers.get('X-Map-Cache')=='MISS'
      assert response.headers.get('X-Map-Diagnostic')
   finally:
    if proc.poll() is None:proc.terminate();proc.wait(10)
    sql(f'DROP TABLE IF EXISTS {schema}.planet_osm_point; DROP SCHEMA {schema}')
   print('FINAL STATIC GENERATION PASS: exact query TTL2s, final PNG hit after raw expiry, active generation rotation bypasses old PNG')
  except Exception:
   log.seek(0);print(log.read()[-10000:]);raise
  finally:
   if proc.poll() is None:proc.terminate();proc.wait(10)
